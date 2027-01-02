//! `site remove <id> --asleep` after another command was cut off, beside an awake site and with every marker.

use super::prepare::{DROP, KEEP, NO_COPIES, empty, prepare, specs, units};
use super::sleep::{run, send};
use super::*;
use crate::removal::BEGUN;
use sokmo_engine::agent::SiteSpec;
use sokmo_engine::copies::RECORD_GONE;

const PLAIN: &str = "site remove 1";
const PLAIN_DROP: &str = "site remove 1 --drop-database";
const NOT_STOPPED: &str = "Put it to sleep again first";

fn prepared(spec: &SiteSpec) -> Result<Machine> {
    let host = empty(spec.web_server)?;
    prepare(&host, spec)?;
    host.calls.take();
    Ok(host)
}

fn remove(host: &Machine, line: &str) -> Result<()> {
    let data = if line.ends_with("--drop-database") {
        NO_COPIES
    } else {
        &[]
    };
    run(host, line, "owner-1", data)
}

/// How many steps `line` has.
fn steps(host: &Machine, line: &str) -> Result<usize> {
    host.steps.set(Some(usize::MAX));
    remove(host, line)?;
    Ok(usize::MAX - host.steps.take().unwrap())
}

fn cut(host: &Machine, line: &str, after: usize) -> Result<()> {
    host.steps.set(Some(after));
    let result = remove(host, line);
    host.steps.set(None);
    result
}

fn dropped(host: &Machine) -> bool {
    let calls = host.calls.borrow();
    calls.iter().any(|call| call.contains("DROP DATABASE IF EXISTS"))
}

/// Refuses without a change. All that may run before that only reads.
fn untouched(host: &Machine, line: &str, why: &str) {
    let (files, units) = (host.files.borrow().clone(), host.units.borrow().clone());
    host.calls.take();
    let error = remove(host, line).unwrap_err().to_string();
    assert!(error.contains(why), "{line}: {error}");
    assert!(files == *host.files.borrow(), "{line}: a file changed");
    assert!(units == *host.units.borrow(), "{line}: a unit changed");
    let calls = host.calls.take();
    let other = calls.iter().find(|call| !call.contains("systemctl is-"));
    assert_eq!(other, None, "{line}");
}

#[test]
fn a_wake_that_was_cut_off_keeps_its_site_and_database() -> Result<()> {
    for spec in specs() {
        // Without a release the units are enabled, and nothing but a timer runs yet.
        for deployed in [true, false] {
            let server = || -> Result<Machine> {
                let host = prepared(&spec)?;
                host.deployed.set(deployed);
                Ok(host)
            };
            let all = steps(&server()?, "site wake 1")?;
            let (mut runs, mut waits) = (0, 0);
            for after in 0..=all {
                for line in [KEEP, DROP] {
                    let host = server()?;
                    let _ = cut(&host, "site wake 1", after);
                    let on: Vec<_> = units().iter().map(|name| host.unit(name)).collect();
                    if saved(&host)?.may_run() {
                        untouched(&host, line, "awake");
                    } else if on.iter().any(|unit| unit.active || unit.enabled) {
                        runs += usize::from(on.iter().any(|unit| unit.active));
                        waits += usize::from(on.iter().all(|unit| !unit.active));
                        untouched(&host, line, NOT_STOPPED);
                        send(&host, "site sleep 1")?;
                        remove(&host, line)?;
                        assert!(!host.exists(&registry::path(1))?);
                    } else {
                        remove(&host, line).with_context(|| format!("{line} after step {after}"))?;
                    }
                }
            }
            assert!(runs > 0 && waits > 0, "{runs} {waits}");
        }
    }
    Ok(())
}

#[test]
fn a_sleep_that_was_cut_off_must_finish_before_the_removal() -> Result<()> {
    for spec in specs() {
        let server = || -> Result<Machine> {
            let host = prepared(&spec)?;
            host.deployed.set(true);
            send(&host, "site wake 1")?;
            Ok(host)
        };
        let mut disabled = 0;
        for after in 0..steps(&server()?, "site sleep 1")? {
            let host = server()?;
            assert!(cut(&host, "site sleep 1", after).is_err());
            let on: Vec<_> = units().iter().map(|name| host.unit(name)).collect();
            if !saved(&host)?.may_run() && on.iter().any(|unit| unit.active) {
                disabled += usize::from(on.iter().all(|unit| !unit.enabled));
                untouched(&host, DROP, NOT_STOPPED);
            }
        }
        assert!(disabled > 0);
    }
    Ok(())
}

#[test]
fn a_database_that_went_is_remembered_by_a_later_run_without_it() -> Result<()> {
    let server = || -> Result<Machine> {
        let host = prepared(&php_spec(1))?;
        host.save(&registry::removing(1), b"asleep-dropped:owner-1")?;
        Ok(host)
    };
    let mut gone = 0;
    for after in 0..steps(&server()?, KEEP)? {
        let host = server()?;
        let _ = cut(&host, KEEP, after);
        if host.exists(&registry::removing(1))? && !host.exists(&registry::path(1))? {
            gone += 1;
            remove(&host, DROP)?;
            assert!(!host.exists(&registry::removing(1))?);
        }
    }
    assert!(gone > 0);
    Ok(())
}

#[test]
fn a_removal_that_began_goes_on_while_something_still_runs() -> Result<()> {
    let host = prepared(&php_spec(1))?;
    host.deployed.set(true);
    let all = steps(&host, "site wake 1")?;
    let host = prepared(&php_spec(1))?;
    host.deployed.set(true);
    assert!(cut(&host, "site wake 1", all - 1).is_err());
    assert!(!saved(&host)?.may_run() && host.unit("app-1-web.service").active);
    host.save(&registry::removing(1), b"timer")?;
    remove(&host, KEEP)?;
    assert!(!host.exists(&registry::path(1))? && !host.unit("app-1-web.service").active);
    Ok(())
}

#[test]
fn a_database_asked_for_later_never_stays_without_a_word() -> Result<()> {
    for spec in specs() {
        for (keep, drop) in [(KEEP, DROP), (PLAIN, PLAIN_DROP), (KEEP, PLAIN_DROP), (PLAIN, DROP)] {
            let all = steps(&prepared(&spec)?, keep)?;
            let (mut late, mut gone) = (0, 0);
            // After all of them, a plain removal without the site ends well, as always.
            for after in 0..all {
                let host = prepared(&spec)?;
                if cut(&host, keep, after).is_ok() {
                    continue;
                }
                let at = || format!("{keep}, {drop} after step {after}");
                let marked = host.exists(&registry::removing(1))?;
                let proved = host
                    .config(&registry::removing(1))?
                    .is_some_and(|marker| marker.contains(":owner-1"));
                host.calls.take();
                if host.exists(&registry::path(1))? {
                    if proved {
                        late += 1;
                        host.copies.set(COPY_SAID);
                        assert!(remove(&host, drop).unwrap_err().to_string().contains(COPY), "{}", at());
                        host.copies.set("");
                    }
                    remove(&host, drop).with_context(at)?;
                    assert!(dropped(&host), "{}", at());
                } else {
                    assert!(marked, "{}", at());
                    gone += 1;
                    let why = if (keep, drop) == (PLAIN, DROP) {
                        BEGUN
                    } else {
                        RECORD_GONE
                    };
                    untouched(&host, drop, why);
                    remove(&host, keep).with_context(at)?;
                }
                assert!(!host.exists(&registry::path(1))? && !host.exists(&registry::removing(1))?);
                assert!(!host.shop.get(), "{}", at());
            }
            assert!((late > 0 || keep == PLAIN) && gone > 0, "{keep}: {late} {gone}");
        }
    }
    Ok(())
}

#[test]
fn a_drop_that_was_cut_off_can_be_repeated() -> Result<()> {
    for spec in specs() {
        for (first, line) in [(KEEP, DROP), (PLAIN, PLAIN_DROP)] {
            let all = steps(&prepared(&spec)?, line)?;
            for after in 0..all {
                let host = prepared(&spec)?;
                if cut(&host, line, after).is_ok() {
                    continue;
                }
                remove(&host, line).with_context(|| format!("{line} after step {after}"))?;
                assert!(dropped(&host) && !host.exists(&registry::removing(1))?);
            }
            // The database goes only in the second run, which is cut off too.
            let host = prepared(&spec)?;
            let kept = steps(&prepared(&spec)?, first)?;
            let record_goes = (0..kept)
                .find(|after| {
                    let host = prepared(&spec).unwrap();
                    let _ = cut(&host, first, *after);
                    !host.exists(&registry::path(1)).unwrap()
                })
                .unwrap();
            assert!(cut(&host, first, record_goes - 1).is_err());
            let files = host.files.borrow().clone();
            let units = host.units.borrow().clone();
            let again = steps(&host, line)?;
            for after in 0..again {
                let host = prepared(&spec)?;
                host.shop.set(false);
                host.joined.set(false);
                host.files.replace(files.clone());
                host.units.replace(units.clone());
                if cut(&host, line, after).is_ok() {
                    continue;
                }
                remove(&host, line).with_context(|| format!("{line} again after step {after}"))?;
                assert!(dropped(&host) && !host.exists(&registry::removing(1))?);
            }
        }
    }
    Ok(())
}

#[test]
fn a_database_on_another_server_is_never_said_to_be_gone() -> Result<()> {
    for (keep, drop) in [(KEEP, DROP), (PLAIN, PLAIN_DROP)] {
        let server = || -> Result<Machine> {
            let host = empty(WebServer::Caddy)?;
            host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
            prepare(&host, &php_spec(1))?;
            Ok(host)
        };
        for after in 0..steps(&server()?, keep)? {
            let host = server()?;
            if cut(&host, keep, after).is_ok() {
                continue;
            }
            let error = remove(&host, drop).unwrap_err().to_string();
            let record = host.exists(&registry::path(1))?;
            assert_eq!(
                error,
                if record { "No local PostgreSQL" } else { RECORD_GONE },
                "{after}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_site_from_before_the_agent_is_not_said_to_be_gone() -> Result<()> {
    let host = empty(WebServer::Caddy)?;
    for marker in [None, Some("asleep:owner-1")] {
        host.install(&registry::removing(1), marker)?;
        host.install(registry::IMPORTS, Some("2:owner-2\n1:owner-1\n"))?;
        for line in [KEEP, DROP] {
            untouched(&host, line, "still switching to the agent");
        }
        host.install(registry::IMPORTS, Some("2:owner-2\n11:owner-1\n"))?;
        remove(&host, KEEP)?;
    }
    Ok(())
}

/// What stands beside the marker.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Beside {
    Asleep,
    Awake,
    Nothing,
}

#[test]
fn the_last_marker_lets_only_the_right_command_go_on() -> Result<()> {
    for beside in [Beside::Asleep, Beside::Awake, Beside::Nothing] {
        let server = |owner: &str| -> Result<Machine> {
            let host = if beside == Beside::Nothing {
                empty(WebServer::Caddy)?
            } else {
                prepared(&php_spec(1))?
            };
            if beside == Beside::Awake {
                host.deployed.set(true);
                send(&host, "site wake 1")?;
            }
            host.save(&registry::removing(1), format!("asleep:{owner}").as_bytes())?;
            host.calls.take();
            Ok(host)
        };

        let host = server("owner-1")?;
        let answer = registry::removal(&host, 1, Some("owner-1"))?;
        assert!(answer.begun);
        assert_eq!(answer.registered, beside != Beside::Nothing);

        let spec = serde_json::to_vec(&php_spec(1))?;
        for (line, data) in [
            ("site apply", &spec[..]),
            ("site prepare 1", &spec),
            ("site wake 1", &[]),
        ] {
            let before = host.files.borrow().clone();
            let units = host.units.borrow().clone();
            let error = run(&host, line, "owner-1", data).unwrap_err().to_string();
            let why = match (line, beside) {
                ("site prepare 1", Beside::Awake) => "already here and awake",
                _ => "Site removal in progress",
            };
            assert!(error.contains(why), "{line}, {beside:?}: {error}");
            assert!(before == *host.files.borrow(), "{line}, {beside:?}");
            assert!(units == *host.units.borrow(), "{line}, {beside:?}");
        }

        for line in [PLAIN, KEEP] {
            let host = server("owner-1")?;
            if beside == Beside::Awake {
                untouched(&host, line, "awake");
                continue;
            }
            remove(&host, line)?;
            assert!(!host.exists(&registry::path(1))? && !host.exists(&registry::removing(1))?);
            assert!(!dropped(&host));
        }
        if beside == Beside::Asleep {
            for line in [PLAIN, KEEP] {
                untouched(&server("somebody")?, line, crate::NUMBER_TAKEN);
            }
        }
    }
    Ok(())
}

#[test]
fn removing_only_asleep_leaves_the_awake_site_of_the_same_account() -> Result<()> {
    for spec in specs() {
        let server = || -> Result<Machine> {
            let host = prepared(&spec)?;
            let mut theirs = php_spec(2);
            theirs.web_server = spec.web_server;
            theirs.share_with = Some(spec.owner.clone());
            host.deployed.set(true);
            crate::apply(&host, theirs, &host.records()?)?;
            host.install("/home/shop/app-2/shared/.env", Some("keep"))?;
            host.calls.take();
            Ok(host)
        };
        let theirs = |host: &Machine| -> Result<_> {
            let mut files = host.files.borrow().clone();
            files.retain(|path, _| path.contains("app-2"));
            // The memory that a PHP site less leaves to it.
            files.remove("/etc/systemd/system/app-2-web.conf");
            let units: Vec<_> = units()
                .iter()
                .map(|name| name.replace("app-1", "app-2"))
                .map(|name| (host.unit(&name), name))
                .collect();
            let site = serde_json::to_string(&registry::one(host, 2)?.unwrap().site)?;
            Ok((files, units, site))
        };
        for line in [KEEP, DROP] {
            let all = steps(&server()?, line)?;
            for after in 0..=all {
                let host = server()?;
                let before = theirs(&host)?;
                assert!(registry::one(&host, 2)?.unwrap().may_run());
                assert!(before.1.iter().any(|(unit, _)| unit.active));
                let result = cut(&host, line, after);
                assert!(theirs(&host)? == before, "{line} cut after step {after}");
                if result.is_err() {
                    remove(&host, line).with_context(|| format!("{line} after step {after}"))?;
                }
                assert!(theirs(&host)? == before, "{line} after step {after}");
                assert!(host.shop.get() && host.joined.get());
                assert!(registry::one(&host, 1)?.is_none() && !host.exists(&registry::removing(1))?);
                let calls = host.calls.take().join("\n");
                // Their database has this name, and nothing asks for it.
                assert!(!calls.contains("shop_2"), "{line} after step {after}");
                assert!(!calls.contains("pkill") && !calls.contains("terminate-user"));
                assert_eq!(calls.contains("DROP DATABASE IF EXISTS \"shop\""), line == DROP);
            }
        }
    }
    Ok(())
}

#[test]
fn an_awake_site_whose_ordinary_removal_has_begun_is_refused() -> Result<()> {
    for spec in specs() {
        for marker in ["timer", "cron", "account:1236"] {
            let host = prepared(&spec)?;
            host.deployed.set(true);
            send(&host, "site wake 1")?;
            host.save(&registry::removing(1), marker.as_bytes())?;
            for line in [KEEP, DROP] {
                untouched(&host, line, "awake");
            }
            assert!(host.unit("app-1-web.service").active);
        }
    }
    Ok(())
}

#[test]
fn the_end_of_a_removal_renews_what_the_other_sites_share() -> Result<()> {
    const SHARED: &str = "/etc/nginx/sites/-protection.conf";
    let host = empty(WebServer::Nginx)?;
    super::prepare::neighbour(&host, WebServer::Nginx)?;
    host.save(
        "/var/lib/sokmo/sites/2.protection",
        &serde_json::to_vec(&super::protected::all_on())?,
    )?;
    crate::protection::refresh(&host, &host.records()?)?;
    let shared = host.config(SHARED)?.context("nothing is shared")?;
    host.install(SHARED, None)?;
    host.save(&registry::removing(1), b"asleep:owner-1")?;
    remove(&host, KEEP)?;
    assert_eq!(host.config(SHARED)?, Some(shared));
    assert!(!host.exists(&registry::removing(1))?);
    Ok(())
}

#[test]
fn only_a_unit_that_is_really_off_lets_a_removal_begin() -> Result<()> {
    for asked in [
        "is-active app-1-web.service",
        "is-active app-1-worker@8.service",
        "is-active app-1-scheduler.timer",
        "is-active app-1-web.socket",
    ] {
        for answer in ["active", "activating", "deactivating", "reloading"] {
            let host = prepared(&php_spec(1))?;
            host.answers.set(Some((asked, answer)));
            untouched(&host, KEEP, NOT_STOPPED);
        }
        for answer in ["inactive", "failed", "unknown"] {
            let host = prepared(&php_spec(1))?;
            host.answers.set(Some((asked, answer)));
            remove(&host, KEEP)?;
            assert!(!host.exists(&registry::path(1))?);
        }
    }
    // `enabled-runtime` is gone at the next start of the server, and so is `linked-runtime`.
    for (answer, goes) in [("enabled", false), ("enabled-runtime", true), ("disabled", true)] {
        let host = prepared(&php_spec(1))?;
        host.answers.set(Some(("is-enabled app-1-web.service", answer)));
        if goes {
            remove(&host, KEEP)?;
        } else {
            untouched(&host, KEEP, NOT_STOPPED);
        }
    }
    Ok(())
}

/// The account is there, and its site has no record yet.
fn half_prepared(spec: &SiteSpec) -> Result<Machine> {
    for after in 0.. {
        let host = empty(spec.web_server)?;
        host.steps.set(Some(after));
        let result = prepare(&host, spec);
        host.steps.set(None);
        assert!(result.is_err(), "no such step");
        if host.shop.get() {
            assert!(host.exists(&registry::creating(1))? && registry::one(&host, 1)?.is_none());
            return Ok(host);
        }
    }
    unreachable!()
}

#[test]
fn a_cut_removal_of_a_half_prepared_site_never_leaves_it_ready_to_run() -> Result<()> {
    for spec in specs() {
        for line in [PLAIN, PLAIN_DROP] {
            let mut recorded = 0;
            for after in 0..=steps(&half_prepared(&spec)?, line)? {
                let server = || -> Result<Machine> {
                    let host = half_prepared(&spec)?;
                    let _ = cut(&host, line, after);
                    Ok(host)
                };
                let host = server()?;
                let begun = host.exists(&registry::removing(1))?;
                if host.exists(&registry::path(1))? {
                    recorded += 1;
                    assert!(begun, "a record without a marker after step {after}");
                }
                let before = host.files.borrow().clone();
                if !begun {
                    // The fake host can make an account again only then.
                    host.deleted.set(false);
                }
                let prepared = prepare(&host, &spec);
                if begun {
                    prepared.unwrap_err();
                    assert!(before == *host.files.borrow(), "step {after}");
                    let error = crate::apply(&host, spec.clone(), &host.records()?).unwrap_err();
                    assert!(error.to_string().contains("removal in progress"), "{error}");
                } else {
                    prepared.with_context(|| format!("after step {after}"))?;
                    assert!(!saved(&host)?.may_run());
                }
                super::prepare::never_ran(&host);
                remove(&host, line).with_context(|| format!("again after step {after}"))?;
                assert!(!host.shop.get() && !host.exists(&registry::creating(1))?);
                assert!(!host.exists(&registry::path(1))? && !host.exists(&registry::removing(1))?);
                host.deleted.set(false);
                prepare(&host, &spec)?;
                super::prepare::never_ran(&host);
            }
            assert!(recorded > 0);
        }
    }
    Ok(())
}

#[test]
fn a_refused_removal_of_a_half_prepared_site_saves_nothing() -> Result<()> {
    let host = half_prepared(&php_spec(1))?;
    host.copies.set(COPY_SAID);
    let before = host.files.borrow().clone();
    let error = remove(&host, PLAIN_DROP).unwrap_err().to_string();
    assert!(error.contains(COPY), "{error}");
    assert!(before == *host.files.borrow());
    prepare(&host, &php_spec(1))?;
    assert!(!saved(&host)?.may_run());
    Ok(())
}
