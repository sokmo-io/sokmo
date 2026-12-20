use super::*;
use std::cell::RefCell;

fn spec(id: u64) -> SiteSpec {
    SiteSpec {
        id,
        owner: format!("owner-{id}"),
        slug: format!("app-{id}"),
        domain: format!("app{id}.example.com"),
        aliases: vec![format!("alias{id}.example.com")],
        port: 8100 + id as u16,
        www_redirect: true,
        workers: 2,
        queues: vec!["high".into(), "default".into()],
        binary_name: "app".into(),
    }
}

#[test]
fn rejects_oversize_and_untrusted_fields() {
    assert_eq!(input(&vec![0; 65536][..]).unwrap().len(), 65536);
    assert!(input(&vec![0; 65537][..]).is_err());
    for field in ["user", "uid", "base_dir", "template", "command"] {
        let mut body = serde_json::to_value(spec(1)).unwrap();
        body[field] = "anything".into();
        assert!(serde_json::from_value::<SiteSpec>(body).is_err());
    }
    for slug in ["../x", "a/b", "panel", "sokmo", "sokmo-panel", "-bad", ""] {
        assert!(
            SiteSpec {
                slug: slug.into(),
                ..spec(1)
            }
            .target()
            .is_err()
        );
    }
    for port in [0, 22, 80, 443, 1023, 2019, 5432, 8000] {
        assert!(SiteSpec { port, ..spec(1) }.target().is_err());
    }
    assert!(validate(&spec(1), &[], Some(8101)).is_err());
    assert!(
        SiteSpec {
            queues: vec!["default\nUser=root".into()],
            ..spec(1)
        }
        .target()
        .is_err()
    );
}

#[test]
fn binds_identity_and_reserves_all_hostnames() {
    let records = [Record {
        site: spec(1),
        user: "site_1".into(),
        uid: 1234,
    }];
    assert!(validate(&spec(2), &records, None).is_ok());
    assert!(validate(&SiteSpec { workers: 3, ..spec(1) }, &records, None).is_ok());
    for invalid in [
        SiteSpec {
            owner: "other".into(),
            ..spec(1)
        },
        SiteSpec {
            slug: "renamed".into(),
            ..spec(1)
        },
        SiteSpec {
            slug: spec(1).slug,
            ..spec(2)
        },
        SiteSpec {
            port: spec(1).port,
            ..spec(2)
        },
        SiteSpec {
            domain: spec(1).aliases[0].clone(),
            ..spec(2)
        },
        SiteSpec {
            aliases: vec!["www.app1.example.com".into()],
            ..spec(2)
        },
    ] {
        assert!(validate(&invalid, &records, None).is_err());
    }
}

#[test]
fn embeds_site_templates_without_privileged_mounts_inside_the_home() {
    let files = render(&spec(7).target().unwrap()).unwrap();
    assert_eq!(files.cron.path, "/etc/cron.d/sokmo-app-7");
    assert!(files.cron.contents.contains("site_7 "));
    assert!(files.caddy.contents.contains("127.0.0.1:8107"));
    assert!(files.worker.contents.contains("--queue=high,default"));
    for file in [files.web, files.worker] {
        assert!(file.contents.contains("User=site_7\n"));
        assert!(file.contents.contains("BindPaths=/home/site_7\n"));
        assert!(!file.contents.contains("\nEnvironmentFile="));
        assert!(!file.contents.contains("{{"));
    }
}

#[derive(Default)]
struct FakeHost(RefCell<Vec<String>>);

impl Host for FakeHost {
    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        self.0.borrow_mut().push(format!("{program} {}", args.join(" ")));
        Ok(String::new())
    }
}

#[test]
fn derives_commands_from_registered_units_and_filters_by_uid() {
    let host = FakeHost::default();
    let site = spec(1).target().unwrap();
    assert!(unit(&host, &site, "edit", "all").is_err());
    assert!(unit(&host, &site, "start", "ssh.service").is_err());
    unit(&host, &site, "restart", "workers").unwrap();
    journal(&host, &site, 1234, "worker", 99999).unwrap();
    journal(&host, &site, 1234, "scheduler", 10).unwrap();
    assert_eq!(
        *host.0.borrow(),
        [
            "/usr/bin/systemctl restart app-1-worker@1.service app-1-worker@2.service",
            "/usr/bin/journalctl --no-pager -o short-iso -n 2000 _UID=1234 _SYSTEMD_UNIT=app-1-worker@1.service _SYSTEMD_UNIT=app-1-worker@2.service",
            "/usr/bin/journalctl --no-pager -o short-iso -n 10 _UID=1234 SYSLOG_IDENTIFIER=app-1-scheduler"
        ]
    );
}

#[test]
fn an_existing_account_cannot_be_claimed_or_rebound() {
    struct Existing;
    impl Host for Existing {
        fn run(&self, _: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            Ok("site_1:x:1234:1234::/home/site_1:/usr/sbin/nologin".into())
        }
    }
    assert!(account(&Existing, "site_1", None, false, true).is_err());
    assert!(account(&Existing, "site_1", Some(1235), false, false).is_err());
}

#[test]
fn rejected_caddy_changes_restore_the_previous_file_without_reloading() {
    struct Reject(RefCell<Option<String>>);
    impl Host for Reject {
        fn config(&self, _: &str) -> Result<Option<String>> {
            Ok(self.0.borrow().clone())
        }
        fn install(&self, _: &str, text: Option<&str>) -> Result<()> {
            *self.0.borrow_mut() = text.map(String::from);
            Ok(())
        }
        fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            assert_eq!(program, "/usr/bin/caddy");
            assert_eq!(args[0], "validate");
            bail!("invalid config")
        }
    }
    let file = render(&spec(2).target().unwrap()).unwrap().caddy;
    for previous in [None, Some("old".to_owned())] {
        let host = Reject(RefCell::new(previous.clone()));
        assert!(caddy(&host, &file, true).is_err());
        assert_eq!(host.0.into_inner(), previous);
    }
}

#[test]
fn postgres_receives_only_checked_sql_over_stdin() {
    struct Postgres;
    impl Host for Postgres {
        fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
            assert_eq!(program, "/usr/sbin/runuser");
            assert_eq!(&args[..4], ["-u", "postgres", "--", "/usr/bin/psql"]);
            assert!(!args.join(" ").contains("secret"));
            let sql = std::str::from_utf8(input)?;
            assert!(sql.contains("sokmo:owner-1"));
            assert!(sql.contains("ALTER ROLE \"site_1\" WITH LOGIN PASSWORD 'secret'"));
            Ok(String::new())
        }
    }
    let record = Record {
        site: spec(1),
        user: "site_1".into(),
        uid: 1234,
    };
    create_database(&Postgres, &record, br#"{"password":"secret"}"#).unwrap();
    assert!(create_database(&Postgres, &record, br#"{"password":"secret","user":"postgres"}"#).is_err());
    assert!(create_database(&Postgres, &record, br#"{"password":"bad'"}"#).is_err());
}
