use super::sleep::{awake, run, send};
use super::*;
use sokmo_engine::agent::SiteSpec;

/// A server that never had the site.
pub(super) fn empty(web_server: WebServer) -> Result<Machine> {
    let host = nginx_server()?;
    // With PostgreSQL, so that the checks of its roles run too.
    host.install("/var/lib/sokmo/role.json", None)?;
    if web_server == WebServer::Caddy {
        host.install("/var/lib/sokmo/web_server.json", None)?;
        host.install(CADDY, Some(OLD_CADDY))?;
    }
    host.known.set(true);
    for name in units() {
        host.units.borrow_mut().insert(name, units::Unit::default());
    }
    host.calls.take();
    Ok(host)
}

pub(super) fn units() -> Vec<String> {
    let mut units: Vec<_> = [
        "web.service",
        "web.socket",
        "hold.service",
        "hold.socket",
        "scheduler.service",
        "scheduler.timer",
        "artisan.service",
    ]
    .iter()
    .map(|unit| format!("app-1-{unit}"))
    .collect();
    units.push("app-1_trial.service".into());
    units.extend((1..=sokmo_engine::MAX_WORKERS).map(|n| format!("app-1-worker@{n}.service")));
    units
}

/// Nothing of the site runs or is enabled now, and no command asked for it, also not for a moment.
pub(super) fn never_ran(host: &Machine) {
    for call in host.calls.take() {
        let asks = call.starts_with(SYSTEMCTL)
            && call.split_whitespace().any(|word| {
                ["start", "enable", "reenable"].contains(&word)
                    || word.contains("restart")
                    || (word == "reload" && call.contains("app-1"))
            });
        assert!(!(asks && call.contains("app-1")), "{call}");
        assert!(!call.contains("systemd-run"), "{call}");
    }
    for name in units() {
        assert_eq!(host.unit(&name), units::Unit::default(), "{name}");
    }
}

pub(super) fn prepare(host: &Machine, spec: &SiteSpec) -> Result<()> {
    run(host, "site prepare 1", &spec.owner, &serde_json::to_vec(spec)?)
}

fn refused(host: &Machine, spec: &SiteSpec, why: &str) {
    let files = host.files.borrow().clone();
    let units = host.units.borrow().clone();
    host.calls.take();
    let error = prepare(host, spec).unwrap_err().to_string();
    assert!(error.contains(why), "{error}");
    assert!(files == *host.files.borrow(), "{why}: a file changed");
    assert!(units == *host.units.borrow(), "{why}: a unit changed");
    // All that may run before a refusal. Each of them only reads.
    let reads = ["/usr/bin/dpkg-query -W ", "/usr/bin/systemctl is-active "];
    let calls = host.calls.take();
    let other = calls
        .iter()
        .find(|call| !reads.iter().any(|read| call.starts_with(read)));
    assert_eq!(other, None, "{why}");
}

pub(super) fn specs() -> [SiteSpec; 3] {
    let nginx = |spec| SiteSpec {
        web_server: WebServer::Nginx,
        ..spec
    };
    [php_spec(1), nginx(php_spec(1)), nginx(at("shop.example.com"))]
}

/// Without the time at which the site came.
fn files(host: &Machine) -> HashMap<String, String> {
    let mut files = host.files.borrow().clone();
    files.remove(&registry::began_path(1));
    files
}

#[test]
fn a_prepared_site_has_all_that_setup_makes_and_never_ran() -> Result<()> {
    for spec in specs() {
        let setup = empty(spec.web_server)?;
        crate::apply(&setup, spec.clone(), &[])?;

        let host = empty(spec.web_server)?;
        prepare(&host, &spec)?;
        assert!(host.shop.get() && host.joined.get());
        let folders = |host: &Machine| -> Vec<String> {
            let calls = host.calls.borrow();
            let folders = calls.iter().filter(|call| call.contains("setfacl"));
            folders.cloned().collect()
        };
        assert_eq!(folders(&host), folders(&setup));
        never_ran(&host);
        let mut record = saved(&host)?;
        assert!(!record.may_run());
        record.asleep = false;
        record.save(&host)?;
        assert_eq!(files(&host), files(&setup));
    }
    Ok(())
}

#[test]
fn a_prepared_site_stays_asleep_until_it_is_woken() -> Result<()> {
    for spec in specs() {
        let host = empty(spec.web_server)?;
        host.deployed.set(true);
        prepare(&host, &spec)?;
        prepare(&host, &spec)?;
        let more = SiteSpec {
            workers: 3,
            ..spec.clone()
        };
        crate::apply(&host, more, &host.records()?)?;
        configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
        assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
        never_ran(&host);
        assert!(!saved(&host)?.may_run());
        send(&host, "site wake 1")?;
        awake(&host);
        refused(&host, &spec, "already here and awake");
    }
    Ok(())
}

/// An awake PHP site with a release, and with the files of a server where it is alone.
pub(super) fn neighbour(host: &Machine, web_server: WebServer) -> Result<()> {
    let site = SiteSpec {
        user: None,
        database: None,
        web_server,
        ..php_spec(2)
    };
    let files = registry::render(host, &site.target()?)?;
    let mut record = registry::Record {
        site,
        user: "site_2".into(),
        uid: 1235,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    };
    record.remember(&files, &record.clone());
    for (path, text) in &record.installed {
        host.install(path, Some(text))?;
    }
    record.save(host)?;
    host.install("/home/site_2/app-2/current", Some("releases/1111111aaaaaaa"))?;
    host.calls.take();
    Ok(())
}

#[test]
fn preparing_a_site_leaves_an_awake_one_beside_it_alone() -> Result<()> {
    const MEMORY: &str = "/etc/systemd/system/app-2-web.conf";
    for spec in specs() {
        let mut host = empty(spec.web_server)?;
        // So little that a second PHP site changes what the first one gets.
        host.memory = Some("MemTotal: 734976 kB");
        neighbour(&host, spec.web_server)?;
        let theirs = || {
            let mut files = host.files.borrow().clone();
            files.retain(|path, _| path.contains("app-2") || path.contains("site_2"));
            let pool = files.remove(MEMORY).unwrap();
            let mut record = registry::one(&host, 2).unwrap().unwrap();
            assert_eq!(record.installed.remove(MEMORY).as_ref(), Some(&pool));
            (files, serde_json::to_string(&record).unwrap(), pool)
        };
        let units = || {
            units()
                .iter()
                .map(|name| name.replace("app-1", "app-2"))
                .map(|name| (host.unit(&name), name))
                .collect::<Vec<_>>()
        };
        let (files, record, pool) = theirs();
        let running = units();
        assert!(host.unit("app-2-web.service").active && host.unit("app-2-worker@1.service").active);

        prepare(&host, &spec)?;
        let (files_after, record_after, pool_after) = theirs();
        assert_eq!(files_after, files);
        assert_eq!(record_after, record);
        assert_eq!(units(), running);
        let calls = host.calls.borrow().clone();
        let about: Vec<_> = calls
            .iter()
            .filter(|call| call.contains("app-2") || call.contains("site_2") || call.contains("sites/2."))
            .filter(|call| !call.starts_with("/usr/bin/getent ") && !call.contains("systemctl is-"))
            // How busy its PHP is.
            .filter(|call| *call != "/run/app-2-web/status.sock")
            .filter(|call| *call != &format!("write {MEMORY}") && *call != &format!("write {}", registry::path(2)))
            .collect();
        // Requests go on during this one.
        let reload = "/usr/bin/systemctl try-reload-or-restart app-2-web.service";
        assert_eq!(about, vec![reload; usize::from(spec.php.is_some())]);
        assert_eq!(pool_after != pool, spec.php.is_some());
        never_ran(&host);
    }
    Ok(())
}

/// The next step of a cut-off preparation.
#[derive(Clone, Copy, PartialEq)]
enum Next {
    Repeat,
    UpdateAndRepeat,
    Remove,
    RemoveAsleep,
}

fn nothing_is_left(host: &Machine, before: &HashMap<String, String>, cut: usize) {
    assert!(!host.shop.get(), "the account is left after step {cut}");
    never_ran(host);
    // The files of the server itself stay, without a word about the site.
    let shared = [IDENT, HBA, guard::RULES, "/etc/systemd/system/sokmo-guard.service"];
    for (path, text) in host
        .files
        .borrow()
        .iter()
        .filter(|(path, text)| before.get(*path) != Some(*text))
    {
        assert!(shared.contains(&path.as_str()), "{path} is left after step {cut}");
        for name in ["shop", "app-1", "1236"] {
            assert!(!text.contains(name), "{name} is in {path} after step {cut}");
        }
    }
}

#[test]
fn prepare_can_be_cut_after_every_step() -> Result<()> {
    for spec in specs() {
        let whole = empty(spec.web_server)?;
        whole.steps.set(Some(usize::MAX));
        prepare(&whole, &spec)?;
        let steps = usize::MAX - whole.steps.take().unwrap();
        assert!(steps > 20);
        for cut in 0..=steps {
            for next in [Next::Repeat, Next::UpdateAndRepeat, Next::Remove, Next::RemoveAsleep] {
                let host = empty(spec.web_server)?;
                let before = host.files.borrow().clone();
                host.steps.set(Some(cut));
                let result = prepare(&host, &spec);
                host.steps.set(None);
                assert!(result.is_ok() || cut < steps, "{result:?}");
                never_ran(&host);
                if let Some(record) = registry::one(&host, 1)? {
                    assert!(!record.may_run(), "awake after step {cut}");
                }
                if next == Next::Remove {
                    send(&host, "site remove 1").with_context(|| format!("remove after step {cut}"))?;
                    nothing_is_left(&host, &before, cut);
                    continue;
                }
                if next == Next::RemoveAsleep {
                    if let Err(error) = send(&host, KEEP) {
                        assert_eq!(error.to_string(), crate::removal::UNKNOWN, "after step {cut}");
                        assert!(registry::one(&host, 1)?.is_none(), "after step {cut}");
                        prepare(&host, &spec)?;
                        send(&host, KEEP)?;
                    }
                    nothing_is_left(&host, &before, cut);
                    continue;
                }
                if next == Next::UpdateAndRepeat {
                    configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
                    never_ran(&host);
                }
                prepare(&host, &spec).with_context(|| format!("again after step {cut}"))?;
                // As after setup, the count of every five minutes shares the memory when a cut came before that.
                crate::change::share_left(&host)?;
                never_ran(&host);
                assert!(!saved(&host)?.may_run());
                if next == Next::Repeat {
                    let (again, once) = (files(&host), files(&whole));
                    let paths: BTreeSet<_> = again.keys().chain(once.keys()).collect();
                    let other = paths.into_iter().find(|path| again.get(*path) != once.get(*path));
                    assert_eq!(other, None, "after step {cut}");
                }
            }
        }
    }
    Ok(())
}

#[test]
fn an_awake_site_is_refused_and_nothing_changes() -> Result<()> {
    for spec in specs() {
        for deployed in [true, false] {
            let host = empty(spec.web_server)?;
            host.deployed.set(deployed);
            crate::apply(&host, spec.clone(), &[])?;
            let moved = SiteSpec {
                port: spec.port + 1000,
                workers: 4,
                ..spec.clone()
            };
            for request in [&spec, &moved] {
                refused(&host, request, "already here and awake");
            }
            assert!(saved(&host)?.may_run() && host.unit("app-1-web.service").enabled);
        }
    }
    Ok(())
}

#[test]
fn a_setup_that_was_cut_off_after_its_record_counts_as_awake() -> Result<()> {
    let host = empty(WebServer::Caddy)?;
    host.reject.set("caddy validate");
    assert!(crate::apply(&host, php_spec(1), &[]).is_err());
    host.reject.set("");
    refused(&host, &php_spec(1), "already here and awake");
    Ok(())
}

#[test]
fn a_sleeping_site_that_still_runs_is_refused() -> Result<()> {
    let host = empty(WebServer::Caddy)?;
    host.deployed.set(true);
    crate::apply(&host, php_spec(1), &[])?;
    host.power.set(Some(1));
    assert!(send(&host, "site sleep 1").is_err());
    host.power.set(None);
    assert!(!saved(&host)?.may_run() && host.unit("app-1-web.service").active);
    let moved = SiteSpec {
        port: 9101,
        ..php_spec(1)
    };
    for request in [&php_spec(1), &moved] {
        refused(&host, request, "Put it to sleep again first");
    }
    send(&host, "site sleep 1")?;
    host.calls.take();
    prepare(&host, &moved)?;
    never_ran(&host);
    Ok(())
}

#[test]
fn a_site_from_before_the_agent_is_refused() -> Result<()> {
    let host = empty(WebServer::Caddy)?;
    host.install(registry::IMPORTS, Some("2:owner-2\n1:owner-1\n"))?;
    refused(&host, &php_spec(1), "still switching to the agent");
    Ok(())
}

#[test]
fn prepare_refuses_what_belongs_to_another_site() -> Result<()> {
    let host = empty(WebServer::Caddy)?;
    let other = registry::Record {
        site: SiteSpec {
            user: Some("docs".into()),
            database: Some("docs_data".into()),
            ..crate::tests::spec(2)
        },
        user: "docs".into(),
        uid: 1235,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    };
    other.save(&host)?;
    let theirs = other.site;
    let conflict = "conflicts with site 2";
    let hostname = |domain: &str| SiteSpec {
        domain: domain.into(),
        ..php_spec(1)
    };
    for (spec, why) in [
        (
            SiteSpec {
                slug: theirs.slug.clone(),
                ..php_spec(1)
            },
            conflict,
        ),
        (
            SiteSpec {
                port: theirs.port,
                ..php_spec(1)
            },
            conflict,
        ),
        (
            SiteSpec {
                database: Some("docs_data".into()),
                ..php_spec(1)
            },
            conflict,
        ),
        (
            SiteSpec {
                user: Some("docs".into()),
                ..php_spec(1)
            },
            "User already registered",
        ),
        (hostname(&theirs.domain), conflict),
        (hostname(&theirs.aliases[0]), conflict),
    ] {
        refused(&host, &spec, why);
    }
    // The machine has no account of that site, which PostgreSQL's list of them would ask for.
    host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
    prepare(&host, &php_spec(1))?;
    never_ran(&host);
    Ok(())
}

#[test]
fn prepare_takes_only_the_settings_of_its_own_site() -> Result<()> {
    let host = empty(WebServer::Caddy)?;
    let asks = |line: &str, owner: &str, spec: &SiteSpec| -> Result<String> {
        Ok(run(&host, line, owner, &serde_json::to_vec(spec)?)
            .unwrap_err()
            .to_string())
    };
    let before = host.files.borrow().clone();
    assert!(asks("site prepare 2", "owner-1", &php_spec(1))?.contains("for another site"));
    assert!(asks("site prepare 1", "other", &php_spec(1))?.contains("for another site"));
    for data in [&b""[..], b"{}", br#"{"id":1,"asleep":true}"#] {
        assert!(run(&host, "site prepare 1", "owner-1", data).is_err());
    }
    assert!(before == *host.files.borrow() && host.calls.take().is_empty());

    prepare(&host, &php_spec(1))?;
    let foreign = SiteSpec {
        owner: "other".into(),
        ..php_spec(1)
    };
    refused(&host, &foreign, crate::NUMBER_TAKEN);
    send(&host, "site wake 1")?;
    refused(&host, &foreign, crate::NUMBER_TAKEN);
    Ok(())
}

pub(super) const KEEP: &str = "site remove 1 --asleep";
pub(super) const DROP: &str = "site remove 1 --asleep --drop-database";
pub(super) const NO_COPIES: &[u8] = br#"{"copies":[]}"#;

fn with_database() -> Result<Machine> {
    let host = empty(WebServer::Caddy)?;
    host.install("/var/lib/sokmo/role.json", None)?;
    prepare(&host, &php_spec(1))?;
    host.calls.take();
    Ok(host)
}

fn removal_refused(host: &Machine, line: &str, owner: &str, data: &[u8], why: &str) {
    let before = host.files.borrow().clone();
    host.calls.take();
    let error = run(host, line, owner, data).unwrap_err().to_string();
    assert!(error.contains(why), "{line}: {error}");
    assert!(before == *host.files.borrow());
    assert_eq!(host.calls.take(), Vec::<String>::new());
}

#[test]
fn removing_only_asleep_leaves_an_awake_site_and_another_owner_alone() -> Result<()> {
    let host = with_database()?;
    for (line, data) in [(KEEP, &[][..]), (DROP, NO_COPIES)] {
        removal_refused(&host, line, "other", data, crate::NUMBER_TAKEN);
    }
    send(&host, "site wake 1")?;
    for (line, data) in [(KEEP, &[][..]), (DROP, NO_COPIES)] {
        removal_refused(&host, line, "owner-1", data, "awake");
    }
    awake(&host);
    send(&host, "site remove 1")?;
    assert!(!host.shop.get());
    Ok(())
}

#[test]
fn removing_only_asleep_still_needs_agreement_to_drop_copies() -> Result<()> {
    let host = with_database()?;
    removal_refused(&host, KEEP, "owner-1", NO_COPIES, "Unexpected input");
    removal_refused(&host, DROP, "owner-1", &[], sokmo_engine::copies::COPIES_NOT_SAID);
    host.copies.set(COPY_SAID);
    let error = run(&host, DROP, "owner-1", NO_COPIES).unwrap_err();
    assert!(error.to_string().contains(COPY));
    assert!(!host.exists(&registry::removing(1))?);
    assert!(!host.calls.take().join("\n").contains("NOLOGIN"));
    let agreed = format!(r#"{{"copies":[{COPY_SAID}]}}"#);
    run(&host, DROP, "owner-1", agreed.as_bytes())?;
    assert!(host.calls.take().join("\n").contains(&format!("ARRAY['{COPY}']")));
    Ok(())
}

#[test]
fn removing_only_asleep_needs_proof_after_a_cut() -> Result<()> {
    let host = empty(WebServer::Caddy)?;
    send(&host, KEEP)?;
    host.save(&registry::creating(1), &serde_json::to_vec(&php_spec(1))?)?;
    removal_refused(&host, KEEP, "owner-1", &[], "asleep");
    host.install(&registry::creating(1), None)?;
    for marker in ["timer", "cron", "account:1236", "dropped:owner-1"] {
        host.save(&registry::removing(1), marker.as_bytes())?;
        removal_refused(&host, KEEP, "owner-1", &[], crate::removal::BEGUN);
    }
    send(&host, "site remove 1")?;
    assert!(!host.exists(&registry::removing(1))?);
    Ok(())
}

#[test]
fn removing_only_asleep_can_be_cut_after_every_step() -> Result<()> {
    let kinds = specs()
        .into_iter()
        .flat_map(|spec| [(KEEP, &[][..]), (DROP, NO_COPIES)].map(|(line, data)| (spec.clone(), line, data)));
    for (spec, line, data) in kinds {
        let prepared = || -> Result<Machine> {
            let host = empty(spec.web_server)?;
            prepare(&host, &spec)?;
            host.calls.take();
            Ok(host)
        };
        let whole = prepared()?;
        whole.steps.set(Some(usize::MAX));
        run(&whole, line, "owner-1", data)?;
        let steps = usize::MAX - whole.steps.take().unwrap();
        assert!(steps > 20);
        let mut after_record = false;
        for cut in 0..=steps {
            let host = prepared()?;
            host.steps.set(Some(cut));
            let result = run(&host, line, "owner-1", data);
            host.steps.set(None);
            assert!(result.is_ok() || cut < steps, "{result:?}");
            let mut calls = host.calls.take();
            if !host.exists(&registry::path(1))? && host.exists(&registry::removing(1))? {
                after_record = true;
                removal_refused(&host, line, "other", data, crate::NUMBER_TAKEN);
            }
            if result.is_err() {
                run(&host, line, "owner-1", data).with_context(|| format!("{line} after step {cut}"))?;
            }
            calls.extend(host.calls.take());
            assert_eq!(
                calls.join("\n").contains("DROP DATABASE IF EXISTS"),
                line == DROP,
                "{cut}"
            );
            assert!(!host.shop.get() && !host.exists(&registry::path(1))?);
            assert!(!host.exists(&registry::removing(1))?);
            crate::change::share_left(&host)?;
            assert!(files(&host) == files(&whole), "{line} after step {cut}");
            if line == DROP {
                removal_refused(&host, line, "owner-1", data, sokmo_engine::copies::RECORD_GONE);
                continue;
            }
            host.calls.take();
            run(&host, line, "owner-1", data)?;
            assert!(host.calls.take().is_empty());
        }
        assert!(after_record);
    }
    Ok(())
}
