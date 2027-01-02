use super::*;
use std::cell::RefCell;

pub(crate) fn spec(id: u64) -> SiteSpec {
    SiteSpec {
        id,
        user: None,
        database: None,
        share_with: None,
        owner: format!("owner-{id}"),
        slug: format!("app-{id}"),
        domain: format!("app{id}.example.com"),
        aliases: vec![format!("alias{id}.example.com")],
        port: 8100 + id as u16,
        www_redirect: true,
        workers: 2,
        queues: vec!["high".into(), "default".into()],
        horizon: false,
        binary_name: "app".into(),
        runtime: None,
        php: None,
        php_settings: Default::default(),
        php_extensions: Default::default(),
        php_extensions_until: None,
        php_extensions_held: Default::default(),
        redirects: vec![],
        arrival: Default::default(),
        web_server: WebServer::Caddy,
        database_kind: Default::default(),
    }
}

fn register(host: &impl Host, spec: SiteSpec, records: &[Record], import: bool) -> Result<Record> {
    super::register(host, spec, records, import, false)
}

#[test]
fn rejects_oversize_and_untrusted_fields() {
    assert_eq!(input(&vec![0; 65536][..], LIMIT).unwrap().len(), 65536);
    assert!(input(&vec![0; 65537][..], LIMIT).is_err());
    for field in ["uid", "base_dir", "template", "command"] {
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
fn site_identity_fields_are_validated_before_registration() {
    let mut site = spec(1);
    site.user = Some("shop".into());
    site.database = Some("shop_data".into());
    assert!(validate(&site, &[], None).is_ok());
    for field in ["user", "database"] {
        for invalid in ["root", "postgres", "../shop", "shop\nother", ""] {
            let mut body = serde_json::to_value(&site).unwrap();
            body[field] = invalid.into();
            let changed: SiteSpec = serde_json::from_value(body).unwrap();
            assert!(changed.target().is_err(), "{field} = {invalid:?}");
        }
    }
    for owner in ["", "../owner", "owner\nother", &"a".repeat(65)] {
        assert!(
            SiteSpec {
                owner: owner.into(),
                ..site.clone()
            }
            .target()
            .is_err()
        );
    }
    assert!(SiteSpec { id: 0, ..site.clone() }.target().is_err());
    assert!(
        validate(
            &SiteSpec {
                share_with: Some("missing".into()),
                ..site
            },
            &[],
            None
        )
        .is_err()
    );
}

#[test]
fn journal_cursors_are_bounded_opaque_tokens() {
    use sokmo_engine::agent::valid_journal_cursor;
    assert!(valid_journal_cursor("s=abc123;i=42;b=DEF"));
    assert!(valid_journal_cursor(&"a".repeat(512)));
    for invalid in [
        "",
        &"a".repeat(513),
        "--follow",
        "a b",
        "a\nb",
        "a\tb",
        "a\0b",
        "a/b",
        "é",
    ] {
        assert!(!valid_journal_cursor(invalid), "{invalid:?}");
    }
}

#[test]
fn binds_identity_and_reserves_all_hostnames() {
    let records = [Record {
        site: spec(1),
        user: "site_1".into(),
        uid: 1234,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    }];
    assert!(validate(&spec(2), &records, None).is_ok());
    assert!(validate(&SiteSpec { workers: 3, ..spec(1) }, &records, None).is_ok());
    // No new site gets a port of MySQL, and one that has it goes on.
    let on_mysql = |id, port| SiteSpec { port, ..spec(id) };
    assert!(validate(&on_mysql(2, 3306), &records, None).is_err());
    assert!(validate(&on_mysql(2, 33060), &records, None).is_err());
    assert!(validate(&on_mysql(1, 3306), &records, None).is_ok());
    for invalid in [
        SiteSpec {
            database: Some("shop".into()),
            ..spec(1)
        },
        SiteSpec {
            share_with: Some("owner-2".into()),
            ..spec(1)
        },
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
        SiteSpec {
            redirects: vec!["app1.example.com".into()],
            ..spec(2)
        },
    ] {
        assert!(validate(&invalid, &records, None).is_err());
    }
}

#[test]
fn embeds_site_templates_without_privileged_mounts_inside_the_home() {
    let files = render(&System, &spec(7).target().unwrap()).unwrap();
    assert_eq!(files.timer.path, "/etc/systemd/system/app-7-scheduler.timer");
    assert!(
        files
            .scheduler
            .contents
            .contains("ConditionPathExists=/home/site_7/app-7/current")
    );
    assert!(files.site.contents.contains("127.0.0.1:8107"));
    assert!(files.worker.contents.contains("--queue=high,default"));
    for file in [files.web, files.worker, files.scheduler] {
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
    unit(&host, &site, "restart", "environment").unwrap();
    assert!(unit(&host, &site, "stop", "environment").is_err());
    let source = |kind| journal_source(&site, 1234, kind, None).unwrap();
    assert!(journal_source(&site, 1234, "ssh.service", None).is_err());
    journal(&host, &source("worker"), 99999, &[]).unwrap();
    journal(&host, &source("scheduler"), 10, &[]).unwrap();
    assert!(journal(&host, &source("worker"), 1, &["json", "--file=/tmp/x"]).is_err());
    journal(&host, &source("worker"), 99999, &["json", "s=abc;i=1"]).unwrap();
    assert_eq!(
        *host.0.borrow(),
        [
            "/usr/bin/systemctl restart app-1-worker@1.service app-1-worker@2.service",
            "/usr/bin/systemctl restart app-1-web.service app-1-worker@1.service app-1-worker@2.service app-1-scheduler.timer",
            "/usr/bin/journalctl --no-pager -o short-iso -n 2000 _UID=1234 _SYSTEMD_UNIT=app-1-worker@1.service _SYSTEMD_UNIT=app-1-worker@2.service",
            "/usr/bin/journalctl --no-pager -o short-iso -n 10 _UID=1234 SYSLOG_IDENTIFIER=app-1-scheduler",
            "/usr/bin/journalctl --no-pager -o json -n 2000 --quiet --output-fields=MESSAGE,_SYSTEMD_UNIT --after-cursor s=abc;i=1 _UID=1234 _SYSTEMD_UNIT=app-1-worker@1.service _SYSTEMD_UNIT=app-1-worker@2.service"
        ]
    );
}

/// A release that never went live says why in the log of its site.
#[test]
fn the_log_of_a_php_site_has_the_trials_too() {
    let mut php = spec(1);
    php.runtime = Some(sokmo_engine::Runtime::Php);
    php.php = Some(sokmo_engine::php::PhpVersion::V8_5);
    for (spec, trials) in [(spec(1), 0), (php, 1)] {
        let source = journal_source(&spec.target().unwrap(), 1234, "web", None).unwrap();
        let trial = "_SYSTEMD_UNIT=app-1_trial.service";
        assert_eq!(source.filters.iter().filter(|filter| *filter == trial).count(), trials);
    }
}

#[test]
fn an_existing_account_cannot_be_claimed_or_rebound() {
    struct Existing;
    impl Host for Existing {
        fn run(&self, _: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            Ok("site_1:x:1234:1234::/home/site_1:/usr/sbin/nologin".into())
        }
    }
    assert!(account(&Existing, "site_1", None, None, true).is_err());
    assert!(account(&Existing, "site_1", Some(1235), None, false).is_err());
}

#[test]
fn rejected_web_server_changes_restore_the_previous_file_without_reloading() {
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
    let files = render(&System, &spec(2).target().unwrap()).unwrap();
    for previous in [None, Some("old".to_owned())] {
        let host = Reject(RefCell::new(previous.clone()));
        assert!(site_file(&host, files.web_server, &files.site, true).is_err());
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
            let password = sql.find("ALTER ROLE \"site_1\" WITH LOGIN PASSWORD 'secret'").unwrap();
            // Sokmo logs statements over 500 ms, and nobody may read a password there.
            for quiet in [
                "log_min_duration_statement = -1",
                "log_statement = 'none'",
                "log_min_error_statement = 'panic'",
            ] {
                assert!(sql.find(quiet).unwrap() < password, "{quiet}");
            }
            Ok(String::new())
        }
    }
    let record = Record {
        site: spec(1),
        user: "site_1".into(),
        uid: 1234,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    };
    create_database(&Postgres, &record, br#"{"password":"secret"}"#).unwrap();
    assert!(create_database(&Postgres, &record, br#"{"password":"secret","user":"postgres"}"#).is_err());
    assert!(create_database(&Postgres, &record, br#"{"password":"bad'"}"#).is_err());
}

#[test]
fn downsizing_batches_all_stops_and_budgets_for_the_restart() {
    let host = FakeHost::default();
    let site = spec(1).target().unwrap();
    crate::excess::stop(&host, &site).unwrap();
    let calls = host.0.borrow();
    let stops: Vec<_> = calls.iter().filter(|c| c.contains("disable --now")).collect();
    assert_eq!(stops.len(), 1);
    assert!(stops[0].ends_with("app-1-worker@3.service app-1-worker@4.service app-1-worker@5.service app-1-worker@6.service app-1-worker@7.service app-1-worker@8.service"));
    drop(calls);
    host.0.take();
    // With Horizon all but the first end, before that one starts again with its new command.
    let horizon = SiteSpec {
        horizon: true,
        runtime: Some(sokmo_engine::Runtime::Php),
        php: Some(sokmo_engine::php::PhpVersion::V8_5),
        ..spec(1)
    };
    crate::excess::stop(&host, &horizon.target().unwrap()).unwrap();
    let calls = host.0.borrow();
    let stop = calls.iter().find(|c| c.contains("disable --now")).unwrap();
    assert!(stop.contains("app-1-worker@2.service app-1-worker@3.service") && !stop.contains("@1."));
    let apply = sokmo_engine::agent::apply(None, spec(1).owner, &site, WebServer::Caddy, None).unwrap();
    assert!(apply.timeout >= sokmo_engine::UNIT_RESTART_TIMEOUT * 2);
}

#[test]
fn retirement_requires_the_root_record_and_the_completed_rename() {
    let keys = "restrict ssh-ed25519 old panel\nssh-ed25519 other admin\n";
    assert_eq!(retirement(None, keys), "pending");
    assert_eq!(retirement(Some("old\n"), keys), "pending");
    assert_eq!(retirement(Some("old\n"), "ssh-ed25519 other admin\n"), "retired old");
}

#[test]
fn only_a_site_without_a_database_takes_another_name_for_it() {
    struct Server {
        role: &'static str,
        taken: bool,
    }
    impl Host for Server {
        fn config(&self, path: &str) -> Result<Option<String>> {
            Ok((path == "/var/lib/sokmo/role.json").then(|| format!("\"{}\"", self.role)))
        }
        fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
            assert_eq!((program, args[1]), ("/usr/sbin/runuser", "postgres"));
            assert!(std::str::from_utf8(input)?.contains("rolname = 'site_1'"));
            ensure!(!self.taken, "A role exists");
            Ok(String::new())
        }
    }
    let records: Vec<Record> = [1, 2]
        .map(|id| Record {
            site: spec(id),
            user: format!("site_{id}"),
            uid: 1234 + id as u32,
            installed: Default::default(),
            coming: Default::default(),
            asleep: false,
        })
        .into();
    let asked = SiteSpec {
        database: Some("shop_2".into()),
        ..spec(1)
    };
    let web = Server {
        role: "app",
        taken: true,
    };
    let both = |taken| Server {
        role: "app_database",
        taken,
    };
    for host in [&web, &both(false)] {
        assert!(rename_database(host, &spec(1), &records).unwrap().is_none());
        let renamed = rename_database(host, &asked, &records).unwrap().unwrap();
        assert_eq!(validate(&asked, &renamed, None).unwrap().database, "shop_2");
        assert_eq!((renamed[0].uid, &renamed[1].site), (records[0].uid, &records[1].site));
    }
    assert!(rename_database(&both(true), &asked, &records).is_err());

    let of_builds = SiteSpec {
        database: Some("sokmo-build".into()),
        ..spec(1)
    };
    let error = rename_database(&web, &of_builds, &records).err().unwrap();
    assert!(
        error.to_string().starts_with("The name sokmo-build is for builds."),
        "{error}"
    );
    // One that has it from before.
    let mut before = records.clone();
    before[0].site = of_builds.clone();
    assert!(rename_database(&web, &of_builds, &before).unwrap().is_none());

    let mut records = records;
    records[0].site.database_kind = DatabaseKind::Mysql;
    assert!(rename_database(&web, &asked, &records).is_err());
}

#[test]
fn a_foreign_role_stops_registration_before_any_account_access() {
    struct Conflict {
        import: bool,
    }
    impl Host for Conflict {
        fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
            assert_eq!(program, "/usr/sbin/runuser");
            assert_eq!(args[1], "postgres");
            let sql = std::str::from_utf8(input)?;
            assert!(sql.contains("rolname = 'site_1'"));
            assert!(sql.contains("IS DISTINCT FROM 'sokmo:owner-1'"));
            assert_eq!(
                sql.contains(" exists and Sokmo did not make it for this site'"),
                !self.import
            );
            assert!(!sql.contains("CREATE ROLE"));
            bail!("A PostgreSQL role already exists for another site.")
        }
    }
    for import in [false, true] {
        let error = register(&Conflict { import }, spec(1), &[], import).err().unwrap();
        assert!(error.to_string().contains("another site"));
    }
}

/// The panel would give the site another user, and one that is registered has to keep it.
#[test]
fn a_role_with_the_name_of_a_registered_user_asks_for_a_person() {
    /// Whose account is being made, and whether it is there.
    struct Taken(Option<&'static str>, bool);
    impl Host for Taken {
        fn config(&self, path: &str) -> Result<Option<String>> {
            let pending = path == "/var/lib/sokmo/sites/site_1.pending";
            Ok(self.0.filter(|_| pending).map(str::to_owned))
        }
        fn run(&self, program: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            if program == "/usr/bin/getent" {
                return Ok(if self.1 {
                    "site_1:x:1234:1234::/home/site_1:"
                } else {
                    ""
                }
                .into());
            }
            bail!("A PostgreSQL role already exists for another site. It is named site_1.")
        }
    }
    let asked = SiteSpec {
        database: Some("orders".into()),
        ..spec(1)
    };
    let record = Record {
        site: asked.clone(),
        user: "site_1".into(),
        uid: 1235,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    };
    let told = |records: &[Record]| {
        let error = register(&Taken(None, false), asked.clone(), records, false)
            .err()
            .unwrap();
        error.to_string()
    };
    assert!(told(&[]).contains("already exists for another site"));
    assert!(told(&[record]).contains("Rename that role"));

    // The database can have the same name.
    let same = Record {
        site: spec(1),
        user: "site_1".into(),
        uid: 1235,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    };
    let error = register(&Taken(None, false), spec(1), &[same], false).err().unwrap();
    assert!(error.to_string().contains("Rename that role"));

    // A setup that was cut off right after it made the account, and three that did not get so far.
    for (host, bound) in [
        (Taken(Some("owner-1"), true), true),
        (Taken(Some("owner-1"), false), false),
        (Taken(Some("owner-2"), true), false),
        (Taken(None, true), false),
    ] {
        let error = register(&host, asked.clone(), &[], false).err().unwrap();
        assert_eq!(error.to_string().contains("Rename that role"), bound);
    }
}

/// An older panel does not know that builds have it.
#[test]
fn a_new_site_cannot_take_the_name_of_builds_and_one_that_has_it_stays() {
    /// Whose account is being made. Every command after the check fails with its name.
    struct Server(Option<&'static str>);
    impl Host for Server {
        fn config(&self, path: &str) -> Result<Option<String>> {
            let pending = path == "/var/lib/sokmo/sites/sokmo-build.pending";
            Ok(self.0.filter(|_| pending).map(str::to_owned))
        }
        fn run(&self, program: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            ensure!(program == "/usr/bin/getent", "asked {program}");
            Ok("sokmo-build:x:1234:1234::/home/sokmo-build:".into())
        }
    }
    let named = |user: &str, database: &str| SiteSpec {
        user: Some(user.into()),
        database: Some(database.into()),
        ..spec(1)
    };
    let told = |host: Server, site: &SiteSpec, records: &[Record], import| {
        let error = register(&host, site.clone(), records, import).err().unwrap();
        error.to_string()
    };
    let refused = "The name sokmo-build is for builds. Choose another one for this site.";
    let goes_on = "asked /usr/sbin/runuser";
    for site in [named("sokmo-build", "shop"), named("shop", "sokmo-build")] {
        assert_eq!(told(Server(None), &site, &[], false), refused);
        let record = Record {
            user: site.target().unwrap().user,
            site: site.clone(),
            uid: 1234,
            installed: Default::default(),
            coming: Default::default(),
            asleep: false,
        };
        assert_eq!(told(Server(None), &site, &[record], false), goes_on);
        assert_eq!(told(Server(None), &site, &[], true), goes_on);
    }
    // An older agent was cut off after it made the account.
    let site = named("sokmo-build", "shop");
    assert_eq!(told(Server(Some("owner-1")), &site, &[], false), goes_on);
    assert_eq!(told(Server(Some("owner-2")), &site, &[], false), refused);
}

#[derive(Default)]
struct Accounts {
    files: RefCell<std::collections::HashMap<String, String>>,
    passwd: RefCell<String>,
    joined: std::cell::Cell<bool>,
}

impl Host for Accounts {
    fn check_directory(&self, path: &str) -> Result<()> {
        assert_eq!(path, "/etc/systemd/system");
        Ok(())
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.files.borrow().get(path).cloned())
    }

    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        self.files
            .borrow_mut()
            .insert(path.into(), std::str::from_utf8(data)?.into());
        Ok(())
    }

    fn install(&self, path: &str, text: Option<&str>) -> Result<()> {
        if let Some(text) = text {
            return self.save(path, text.as_bytes());
        }
        self.files.borrow_mut().remove(path);
        Ok(())
    }

    fn check_home(&self, home: &str, uid: u32, gid: u32, _: bool) -> Result<()> {
        assert_eq!((home, uid, gid), ("/home/site_1", 1234, 1234));
        Ok(())
    }

    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        match (program, args[0]) {
            (SYSTEMCTL, "is-enabled") => Ok("enabled".into()),
            (SYSTEMCTL, "daemon-reload") | ("/usr/sbin/nft", "-c" | "-f") => Ok(String::new()),
            ("/usr/sbin/runuser", _) => Ok(String::new()),
            ("/usr/bin/getent", "passwd") => Ok(self.passwd.borrow().clone()),
            ("/usr/bin/getent", "group") if args[1] == "site_1" => Ok(String::new()),
            ("/usr/bin/getent", "group") => Ok("site_1:x:1234:".into()),
            ("/usr/bin/id", _) if self.joined.get() => Ok("sokmo-sites site_1".into()),
            ("/usr/bin/id", _) => Ok("site_1".into()),
            ("/usr/sbin/useradd", _) => {
                assert_eq!(
                    self.config("/var/lib/sokmo/sites/site_1.pending")?.as_deref(),
                    Some("owner-1")
                );
                assert!(args.contains(&"sokmo-owner-1"));
                *self.passwd.borrow_mut() = "site_1:x:1234:1234:sokmo-owner-1:/home/site_1:/usr/sbin/nologin".into();
                bail!("interrupted after useradd")
            }
            ("/usr/sbin/usermod", _) => {
                assert!(self.config(&registry::path(1))?.is_some());
                self.joined.set(true);
                bail!("interrupted after usermod")
            }
            _ => panic!("unexpected command {program} {args:?}"),
        }
    }
}

#[test]
fn account_creation_resumes_after_useradd_and_group_assignment() {
    let host = Accounts::default();
    let create = || register(&host, spec(1), &[], false);
    assert_eq!(create().err().unwrap().to_string(), "interrupted after useradd");
    let foreign = SiteSpec {
        owner: "someone-else".into(),
        ..spec(1)
    };
    assert!(register(&host, foreign, &[], false).is_err());
    assert_eq!(create().err().unwrap().to_string(), "interrupted after usermod");
    let saved: Record = serde_json::from_str(&host.config(&registry::path(1)).unwrap().unwrap()).unwrap();
    assert_eq!(saved.uid, 1234);
    register(&host, spec(1), &[saved], false).unwrap();
    assert!(host.joined.get());
}

#[test]
fn a_new_site_notes_once_when_it_began() -> Result<()> {
    let host = Accounts::default();
    let create = |records: &[Record], import| register(&host, spec(1), records, import);
    // As in the test before, it takes three calls.
    assert!(create(&[], false).is_err() && create(&[], false).is_err());
    let began = registry::began(&host, 1)?.context("no time")?;
    assert!(updates::now()?.abs_diff(began) < 60);
    host.save(&registry::began_path(1), b"1700000000")?;
    let saved: Record = serde_json::from_str(&host.config(&registry::path(1))?.unwrap())?;
    create(&[saved], false)?;
    assert_eq!(registry::began(&host, 1)?, Some(1_700_000_000));

    // This one worked here before the agent knew about it.
    let host = Accounts::default();
    *host.passwd.borrow_mut() = "site_1:x:1234:1234::/home/site_1:/usr/sbin/nologin".into();
    host.save("/var/lib/sokmo/site_1", b"owner-1:1234")?;
    assert!(register(&host, spec(1), &[], true).is_err());
    assert!(host.config(&registry::path(1))?.is_some());
    assert_eq!(registry::began(&host, 1)?, None);
    Ok(())
}

#[test]
fn the_log_of_a_site_begins_with_the_site() -> Result<()> {
    struct Lines;
    impl Host for Lines {
        fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            if program != JOURNALCTL {
                return Ok(String::new());
            }
            let cursor = args.iter().any(|arg| arg.starts_with("--after-cursor"));
            // journalctl refuses both together.
            assert_ne!(args.contains(&"--since=@1700000000"), cursor, "{args:?}");
            Ok(String::new())
        }
    }
    let source = journal_source(&spec(1).target()?, 1234, "web", Some(1_700_000_000))?;
    journal(&Lines, &source, 10, &[])?;
    journal(&Lines, &source, 10, &["json"])?;
    journal(&Lines, &source, 10, &["json", "s=abc;i=1"])?;
    let line = |second: u64| format!("{{\"__REALTIME_TIMESTAMP\":\"{second}000000\",\"MESSAGE\":\"{second}\"}}\n");
    let lines = line(1_699_999_999) + &line(1_700_000_000);
    assert_eq!(source.of_the_site(lines), line(1_700_000_000));
    Ok(())
}

#[test]
fn import_approval_alone_cannot_claim_an_existing_account() {
    let host = Accounts::default();
    *host.passwd.borrow_mut() = "site_1:x:1234:1234::/home/site_1:/usr/sbin/nologin".into();
    for import in [false, true] {
        assert!(register(&host, spec(1), &[], import).is_err());
    }
    for mark in ["owner-1:999", "other:1234", "owner-1:pending"] {
        host.save("/var/lib/sokmo/site_1", mark.as_bytes()).unwrap();
        assert!(register(&host, spec(1), &[], true).is_err());
    }
    assert!(!host.joined.get());
}

#[test]
fn site_keys_close_open_sessions_only_when_a_key_is_taken_away() {
    const A: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv a@laptop";
    const B: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKgJOUNrHbxyABo7DqCDM1/zAFBkOxENaJvCSzg3Vve1 b@laptop";
    struct Keys {
        files: RefCell<std::collections::HashMap<String, String>>,
        calls: RefCell<Vec<String>>,
        sshd_reads_root_file: bool,
        /// Processes left in the login slice after each check, popped one check at a time.
        sessions: RefCell<Vec<usize>>,
        kills: RefCell<usize>,
    }
    impl Host for Keys {
        fn config(&self, path: &str) -> Result<Option<String>> {
            Ok(self.files.borrow().get(path).cloned())
        }
        fn install(&self, path: &str, text: Option<&str>) -> Result<()> {
            match text {
                Some(text) => self.files.borrow_mut().insert(path.to_owned(), text.to_owned()),
                None => self.files.borrow_mut().remove(path),
            };
            Ok(())
        }
        fn save(&self, path: &str, data: &[u8]) -> Result<()> {
            self.install(path, Some(std::str::from_utf8(data).unwrap()))
        }
        fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
            if program == "/usr/sbin/sshd" && self.sshd_reads_root_file {
                return Ok("authorizedkeysfile /etc/ssh/sokmo/authorized_keys/%u\nallowtcpforwarding local\npermitopen 127.0.0.1:5432\npermitlisten none\nallowstreamlocalforwarding no\n".into());
            }
            Ok(String::new())
        }
        fn kill_user_slice(&self, uid: u32) -> Result<()> {
            assert_eq!(uid, 1001);
            *self.kills.borrow_mut() += 1;
            Ok(())
        }
        fn user_slice_processes(&self, _: u32) -> Result<usize> {
            Ok(self.sessions.borrow_mut().pop().unwrap_or_default())
        }
    }
    let host = Keys {
        files: RefCell::new(Default::default()),
        calls: RefCell::new(Vec::new()),
        sshd_reads_root_file: true,
        sessions: RefCell::new(Vec::new()),
        kills: RefCell::new(0),
    };
    let site = spec(1).target().unwrap();
    let version = std::cell::Cell::new(0u64);
    let keys = |list: &[&str]| {
        version.set(version.get() + 1);
        SiteKeys {
            database_address: Some(std::net::Ipv4Addr::LOCALHOST.into()),
            database_kind: Default::default(),
            version: version.get(),
            keys: list.iter().map(|key| (*key).to_owned()).collect(),
        }
    };
    let key_file = "/etc/ssh/sokmo/authorized_keys/site_1";
    let called = |needle: &str| host.calls.borrow().iter().any(|call| call.contains(needle));

    host.install(key_file, Some(&format!("restrict,pty {A}\n"))).unwrap();
    upgrade_site_keys(
        &host,
        &Record {
            site: spec(1),
            user: site.user.clone(),
            uid: 1001,
            installed: Default::default(),
            coming: Default::default(),
            asleep: false,
        },
        &[],
    )
    .unwrap();
    assert_eq!(host.config(key_file).unwrap().unwrap(), format!("{SITE_OPTIONS}{A}\n"));
    site_keys(&host, &[], &site, 1001, keys(&[A, B])).unwrap();
    let file = host.files.borrow().get(key_file).cloned().unwrap();
    assert!(
        file.lines()
            .all(|line| line.starts_with("restrict,pty,port-forwarding,permitopen=\"127.0.0.1:5432\" ssh-ed25519 ")),
        "{file}"
    );
    assert!(called("/usr/sbin/usermod --shell /bin/bash site_1"));
    assert!(called("/usr/sbin/sshd -T -C user=site_1,host=localhost,addr=127.0.0.1"));
    assert_eq!(
        host.files.borrow().get("/etc/cron.deny").map(String::as_str),
        Some("site_1\n")
    );
    assert!(!called("loginctl") && !called("crontab"));

    // The same keys again: nobody is thrown out, and cron.deny does not grow.
    site_keys(&host, &[], &site, 1001, keys(&[B, A])).unwrap();
    assert!(!called("loginctl"));
    assert_eq!(
        host.files.borrow().get("/etc/cron.deny").map(String::as_str),
        Some("site_1\n")
    );

    // One taken away: the crontab goes, sessions end, and the slice is killed until it is empty.
    *host.sessions.borrow_mut() = vec![0, 2];
    site_keys(&host, &[], &site, 1001, keys(&[B])).unwrap();
    assert!(called("/usr/bin/crontab -r -u site_1"));
    assert!(called("/usr/bin/loginctl terminate-user site_1"));
    assert_eq!(*host.kills.borrow(), 2);

    // A slow request with an older list is ignored: it must not put A back.
    let stale = SiteKeys {
        database_address: Some(std::net::Ipv4Addr::LOCALHOST.into()),
        database_kind: Default::default(),
        version: 1,
        keys: vec![A.to_owned(), B.to_owned()],
    };
    site_keys(&host, &[], &site, 1001, stale).unwrap();
    let file = host.files.borrow().get(key_file).cloned().unwrap();
    assert!(!file.contains("a@laptop"), "{file}");

    // None left: the file goes and the shell is nologin again.
    host.calls.borrow_mut().clear();
    site_keys(&host, &[], &site, 1001, keys(&[])).unwrap();
    assert!(!host.files.borrow().contains_key(key_file));
    assert!(called("/usr/sbin/usermod --shell /usr/sbin/nologin site_1"));

    // A request with options is refused before anything is written.
    let before = host.files.borrow().clone();
    assert!(
        site_keys(
            &host,
            &[],
            &site,
            1001,
            keys(&["command=\"sh\" ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7Rwcs"])
        )
        .is_err()
    );
    assert_eq!(*host.files.borrow(), before);
}

#[test]
fn site_keys_refuse_a_shell_while_sshd_reads_keys_from_home() {
    struct OldSshd(RefCell<Vec<String>>);
    impl Host for OldSshd {
        fn config(&self, _: &str) -> Result<Option<String>> {
            Ok(None)
        }
        fn install(&self, path: &str, _: Option<&str>) -> Result<()> {
            panic!("wrote {path}")
        }
        fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            self.0.borrow_mut().push(format!("{program} {}", args.join(" ")));
            Ok("authorizedkeysfile .ssh/authorized_keys .ssh/authorized_keys2\n".into())
        }
    }
    let host = OldSshd(RefCell::new(Vec::new()));
    let site = spec(1).target().unwrap();
    let request = SiteKeys {
        database_address: Some(std::net::Ipv4Addr::LOCALHOST.into()),
        database_kind: Default::default(),
        version: 1,
        keys: vec!["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv".into()],
    };
    let error = site_keys(&host, &[], &site, 1001, request).unwrap_err().to_string();
    assert!(error.contains("sokmo-agent configure"), "{error}");
    assert!(host.0.borrow().iter().all(|call| !call.contains("usermod")));
}

#[test]
fn ending_sessions_fails_when_a_session_will_not_die() {
    struct Stuck;
    impl Host for Stuck {
        fn session_poll_interval(&self) -> std::time::Duration {
            std::time::Duration::ZERO
        }
        fn run(&self, _: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            Ok(String::new())
        }
        fn kill_user_slice(&self, _: u32) -> Result<()> {
            Ok(())
        }
        fn user_slice_processes(&self, _: u32) -> Result<usize> {
            Ok(1)
        }
    }
    assert!(end_sessions(&Stuck, "site_1", 1001).is_err());
}

#[test]
fn older_records_default_to_the_sites_numeric_account_and_role() -> Result<()> {
    let record = Record::decode(&serde_json::json!({"site":spec(7),"uid":1234}).to_string(), None)?;
    assert_eq!(record.user, "site_7");
    assert_eq!(record.site.target()?.database, "site_7");
    let mut renamed = spec(7);
    renamed.user = Some("other".into());
    assert!(validate(&renamed, &[record], None).is_err());
    renamed.user = Some("site_8".into());
    assert!(validate(&renamed, &[], None).is_err());
    Ok(())
}

/// Servers keep these files. A changed byte rewrites the files of every site at the next update.
#[test]
fn sites_without_php_keep_their_exact_files() {
    use md5::{Digest, Md5};
    let mut plain = spec(2);
    plain.aliases.clear();
    plain.queues.clear();
    plain.www_redirect = false;
    let sum = |spec: SiteSpec| {
        let files = render(&System, &spec.target().unwrap()).unwrap();
        registry::all(&files)
            .into_iter()
            .map(|file| {
                let hash = Md5::digest(format!("{}\n{}", file.path, file.contents));
                hash.iter().map(|byte| format!("{byte:02x}")).collect::<String>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        sum(spec(1)),
        [
            "a43bcc471849d5863a66e845b337b6f1",
            "a2b49f0aeb2c71583142f14b0d26dd81",
            "7832ce8bb64d3358aeb889e8308b5831",
            "8c358c4d24b5d7e7952f3323acfb341c",
            "a09e3725f78f0a20a07898d4f18aab37",
        ]
    );
    assert_eq!(
        sum(plain),
        [
            "d74d4e63ff0084df260e996be90aa0ae",
            "52a268701e9c419500101ed5360ca7f6",
            "22ad6c6549951d763dfb234135b8ab17",
            "8efe5aeb3f7c0d99e63eb08dfc1aead9",
            "098986851588f972d87251c7e5ef5e1e",
        ]
    );
}

fn php_site() -> (SiteTarget, SiteFiles) {
    let spec = SiteSpec {
        runtime: Some(sokmo_engine::Runtime::Php),
        php: Some(sokmo_engine::php::PhpVersion::V8_5),
        ..spec(1)
    };
    struct Memory;
    impl Host for Memory {
        fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            assert_eq!((program, args), ("/usr/bin/cat", &["/proc/meminfo"][..]));
            Ok("MemTotal:        2010000 kB\n".into())
        }
    }
    let site = spec.target().unwrap();
    let files = render(&Memory, &site).unwrap();
    (site, files)
}

/// Answers `readlink` and `is-active`, and records everything else.
struct Releases {
    current: &'static str,
    state: &'static str,
}

impl Host for Releases {
    fn run(&self, _: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        Ok(match args[0] {
            "is-active" => format!("{}\n", self.state),
            _ => {
                assert_eq!(args[..3], ["-u", "site_1", "--"], "only the site's user reads its home");
                self.current.into()
            }
        })
    }
}

#[test]
fn release_tasks_run_as_the_site_in_the_sandbox_of_its_services() {
    let (site, files) = php_site();
    let host = Releases {
        current: "releases/1111111aaaaaaa-7\n",
        state: "inactive",
    };
    let run = |folder: &str, task: &str| release::prepare(&host, &site, &files, folder, task);
    let migrate = run("2222222bbbbbbb", "migrate").unwrap().unwrap();
    let release = format!("{}/releases/2222222bbbbbbb", site.base_dir);
    for expected in [
        "--wait".to_owned(),
        "--uid=site_1".into(),
        "--gid=site_1".into(),
        "--unit=app-1-artisan.service".into(),
        format!("--working-directory={release}"),
        format!("--setenv=VIEW_COMPILED_PATH={release}/bootstrap/cache/views"),
        "--setenv=COLUMNS=2000".into(),
    ] {
        assert!(migrate.contains(&expected), "{expected} in {migrate:?}");
    }
    // The live release has the settings of before in its cache.
    let own_cache = |args: &[String]| args.iter().any(|arg| arg.starts_with("--setenv=APP_CONFIG_CACHE="));
    assert!(migrate.contains(&format!(
        "--setenv=APP_CONFIG_CACHE={release}/bootstrap/cache/config.migrate.php"
    )));
    for task in ["check", "optimize", "link", "interrupt"] {
        assert!(!own_cache(&run("current", task).unwrap().unwrap()), "{task}");
    }
    let end = migrate.iter().position(|arg| arg == "--").unwrap();
    assert_eq!(
        migrate[end + 1..],
        ["/usr/bin/php8.5", "artisan", "migrate", "--force", "--no-interaction"]
    );
    // Every protection of the scheduler, whatever it is.
    let protections = files.scheduler.contents.split_once("SyslogIdentifier=").unwrap().1;
    let protections: Vec<_> = protections
        .lines()
        .skip(1)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| format!("--property={line}"))
        .collect();
    assert!(protections.len() > 25, "{protections:?}");
    for protection in &protections {
        assert!(migrate.contains(protection), "{protection}");
    }

    // Only `storage:link` may make links, and it loses nothing else.
    let missing = |args: &[String]| {
        let lost = protections.iter().filter(|line| !args.contains(line));
        lost.cloned().collect::<Vec<_>>()
    };
    for task in ["check", "optimize", "interrupt"] {
        assert!(missing(&run("current", task).unwrap().unwrap()).is_empty(), "{task}");
    }
    let lost = missing(&run("current", "link").unwrap().unwrap());
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert!(lost[0].starts_with("--property=SystemCallFilter=~symlink symlinkat "));

    let live = run("current", "optimize").unwrap().unwrap();
    assert!(live.contains(&format!(
        "--working-directory={}/releases/1111111aaaaaaa-7",
        site.base_dir
    )));
}

#[test]
fn an_own_command_has_the_sandbox_of_the_site_and_is_in_no_argument() {
    let (site, files) = php_site();
    let host = Releases {
        current: "releases/1111111aaaaaaa-7\n",
        state: "inactive",
    };
    let run = |folder: &str, command: &str| release::own_command(&host, &site, &files, folder, command.as_bytes());
    let args = run("2222222bbbbbbb", "php artisan app:warm --key=planted").unwrap();
    assert!(!args.join(" ").contains("planted"));
    let check = release::prepare(&host, &site, &files, "2222222bbbbbbb", "check")
        .unwrap()
        .unwrap();
    // All that a task of a deploy has, but for the time.
    let end = check.iter().position(|arg| arg == "--").unwrap();
    for arg in check[..end].iter().filter(|arg| !arg.contains("RuntimeMaxSec=")) {
        assert!(args.contains(arg), "{arg}");
    }
    assert!(args.contains(&"--property=RuntimeMaxSec=600".into()));
    assert!(args.last().unwrap().contains("/usr/bin/php8.5"));
    for (folder, command) in [("../etc", "true"), ("2222222bbbbbbb", ""), ("2222222bbbbbbb", "a\0b")] {
        assert!(run(folder, command).is_err(), "{folder} {command:?}");
    }

    // What it says and how it ends is what a shell does with it.
    let shell = |command: &str| {
        let at = args.iter().position(|arg| arg == "/bin/bash").unwrap();
        let script = args.last().unwrap().replace("/usr/bin/php8.5", "/bin/echo PHP");
        let mut child = std::process::Command::new("/bin/bash")
            .args(&args[at + 1..args.len() - 1])
            .arg(script)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), command.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        (output.status.code().unwrap(), String::from_utf8(output.stdout).unwrap())
    };
    assert_eq!(
        shell("php artisan 'a  b'\necho done"),
        (0, "PHP artisan a  b\ndone\n".into())
    );
    // The first line that fails is the last one, also in front of a pipe.
    assert_eq!(shell("echo one\n(exit 3)\necho two"), (3, "one\n".into()));
    assert_eq!(shell("(exit 4) | cat\necho two").0, 4);
    // It never waits for somebody to type.
    assert_eq!(shell("cat\necho done"), (0, "done\n".into()));
}

#[test]
fn release_tasks_accept_only_a_release_and_a_known_task() {
    let (site, files) = php_site();
    let host = |current, state| Releases { current, state };
    let ready = host("", "inactive");
    for folder in [
        "",
        "..",
        "../../etc",
        "/etc",
        "1111111aaaaaaa/..",
        "1111111aaaaaaa;id",
        "--help",
    ] {
        assert!(
            release::prepare(&ready, &site, &files, folder, "check").is_err(),
            "{folder:?}"
        );
    }
    for task in ["", "tinker", "migrate --seed", "Migrate"] {
        assert!(
            release::prepare(&ready, &site, &files, "1111111aaaaaaa", task).is_err(),
            "{task:?}"
        );
    }
    // Before the first deploy there is nothing to do.
    assert!(
        release::prepare(&ready, &site, &files, "current", "optimize")
            .unwrap()
            .is_none()
    );
    for current in ["/etc", "../other/releases/1111111aaaaaaa", "releases/../../other"] {
        let moved = host(current, "inactive");
        assert!(
            release::prepare(&moved, &site, &files, "current", "optimize").is_err(),
            "{current}"
        );
    }
    for state in ["active", "activating", "deactivating"] {
        let busy = host("", state);
        let error = release::prepare(&busy, &site, &files, "1111111aaaaaaa", "migrate").unwrap_err();
        assert!(error.to_string().contains("still running"), "{error}");
    }
    let rust = spec(2).target().unwrap();
    let files = render(&System, &rust).unwrap();
    assert!(release::prepare(&ready, &rust, &files, "1111111aaaaaaa", "check").is_err());
}

#[test]
fn php_sites_reload_the_web_server_where_others_restart_it() {
    let host = FakeHost::default();
    let (site, _) = php_site();
    unit(&host, &site, "restart", "environment").unwrap();
    unit(&host, &site, "reload", "web").unwrap();
    assert!(unit(&host, &site, "reload", "workers").is_err());
    assert!(unit(&host, &spec(1).target().unwrap(), "reload", "web").is_err());
    // Nobody knows anything about this site, so PHP reloads.
    unit(&host, &site, "refresh", "web").unwrap();
    assert!(unit(&host, &site, "refresh", "workers").is_err());
    assert!(unit(&host, &spec(1).target().unwrap(), "refresh", "web").is_err());
    host.0.borrow_mut().retain(|call| call.contains("systemctl"));
    assert_eq!(
        *host.0.borrow(),
        [
            "/usr/bin/systemctl restart app-1-worker@1.service app-1-worker@2.service app-1-scheduler.timer",
            "/usr/bin/systemctl reload-or-restart app-1-web.service",
            "/usr/bin/systemctl reload-or-restart app-1-web.service",
            "/usr/bin/systemctl reload-or-restart app-1-web.service",
        ]
    );
}

/// A server where a restart lasts until the test ends it. Each command runs in a thread of its own.
struct Slow {
    locks: std::path::PathBuf,
    restart: Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>,
}

impl Host for Slow {
    fn lock_dir(&self) -> std::path::PathBuf {
        self.locks.clone()
    }

    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        assert_eq!(program, SYSTEMCTL);
        if let Some((began, end)) = self.restart.as_ref().filter(|_| args[0] == "restart") {
            began.send(())?;
            end.recv()?;
        }
        Ok("active".into())
    }
}

#[test]
fn a_long_restart_holds_up_only_its_own_site() {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    let dir = tempfile::tempdir().unwrap();
    let begin = |command: &str, restart| {
        let (tell, done) = channel();
        let host = Slow {
            locks: dir.path().into(),
            restart,
        };
        let command = command.to_owned();
        std::thread::spawn(move || {
            let args: Vec<_> = command.split(' ').collect();
            let data = match args[..] {
                ["site", "apply"] => serde_json::to_vec(&spec(1)).unwrap(),
                _ => Vec::new(),
            };
            let (_site, locks) = command_locks(&host, &args, &data).unwrap();
            if let ["unit", id, verb, kind] = args[..] {
                let record = Record {
                    site: spec(id.parse().unwrap()),
                    user: format!("site_{id}"),
                    uid: 1234,
                    installed: Default::default(),
                    coming: Default::default(),
                    asleep: false,
                };
                let site = record.site.target().unwrap();
                unit_command(&host, &record, &site, verb, kind, locks).unwrap();
            }
            let _ = tell.send(());
        });
        done
    };
    let soon = Duration::from_secs(10);

    let ((began, begun), (finish, end)) = (channel(), channel());
    let restart = begin("unit 1 restart workers", Some((began, end)));
    begun.recv_timeout(soon).unwrap();
    for command in [
        "unit 1 is-active workers",
        "unit 2 is-active all",
        "unit 2 restart workers",
        "site remove 2",
    ] {
        assert!(begin(command, None).recv_timeout(soon).is_ok(), "{command} waits");
    }
    let own = [
        "unit 1 restart all",
        "site apply",
        "site remove 1",
        "site remove 1 --drop-database",
        "site release 1 1111111aaaaaaa migrate",
    ]
    .map(|command| (command, begin(command, None)));
    for (command, done) in &own {
        assert!(
            done.recv_timeout(Duration::from_millis(100)).is_err(),
            "{command} began"
        );
    }
    finish.send(()).unwrap();
    restart.recv_timeout(soon).unwrap();
    for (command, done) in &own {
        assert!(done.recv_timeout(soon).is_ok(), "{command} never began");
    }
}

pub(crate) fn three_entries(host: &impl Host) -> Result<Vec<(String, Result<Record>)>> {
    Ok((1..=3)
        .filter_map(|id| {
            registry::one(host, id)
                .transpose()
                .map(|record| (registry::path(id), record))
        })
        .collect())
}

pub(crate) fn three_records(host: &impl Host) -> Result<()> {
    for id in 1..=3 {
        let mut site = spec(id);
        site.database_kind = DatabaseKind::Mysql;
        site.runtime = Some(sokmo_engine::Runtime::Php);
        site.php = Some(sokmo_engine::php::PhpVersion::V8_4);
        let record = Record {
            site,
            user: format!("site_{id}"),
            uid: 1000,
            installed: Default::default(),
            coming: Default::default(),
            asleep: false,
        };
        host.install(&registry::path(id), Some(&serde_json::to_string(&record)?))?;
    }
    Ok(())
}
