//! What the other sites can do while systemd waits for a worker of the first one.

use sokmo_engine::agent::SiteSpec;

use super::*;
use crate::host::{try_lock, try_own_lock, try_site_locks};

const LAST_WORKERS: &str = "disable --now app-1-worker@1.service";

/// The first site has a user of its own, and so has the second.
fn two(first: SiteSpec) -> Result<Machine> {
    let host = Machine::default();
    host.php.set(true);
    host.known.set(true);
    host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
    host.install(CADDY, Some(OLD_CADDY))?;
    crate::apply(&host, first, &[])?;
    let second = registry::Record {
        site: crate::tests::spec(2),
        user: "site_2".into(),
        uid: 1235,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    };
    second.save(&host)?;
    apply(&host, crate::tests::spec(2))?;
    host.calls.take();
    Ok(host)
}

fn apply(host: &Machine, spec: SiteSpec) -> Result<()> {
    let locks = crate::command_locks(host, &["site", "apply"], &serde_json::to_vec(&spec)?)?;
    let records = registry::for_apply(host, &spec)?;
    crate::apply_site(host, spec, &records, false, locks)
}

/// As `site remove 1` does it.
fn remove(host: &Machine) -> Result<()> {
    let locks = crate::command_locks(host, &["site", "remove", "1"], &[])?;
    crate::remove_site(
        host,
        &host.records()?,
        1,
        crate::removal::When::Always,
        None,
        Some(locks),
    )
    .map(drop)
}

fn others_wait(host: &Machine) -> Result<()> {
    // Not as an error: the command can have failed before, and that one would hide it.
    assert!(try_site_locks(host)?.is_none(), "the others went on");
    Ok(())
}

/// The second site gets another port and domain, and its workers start again.
fn others_go_on(host: &Machine) -> Result<()> {
    ensure!(try_site_locks(host)?.is_some(), "the others wait");
    ensure!(try_lock(host.php_lock())?.is_some(), "the other PHP sites wait");
    let moved = SiteSpec {
        domain: "new.example.com".into(),
        port: 9102,
        ..crate::tests::spec(2)
    };
    apply(host, moved)?;
    let record = registry::one(host, 2)?.context("gone")?;
    let (_own, locks) = crate::command_locks(host, &["unit", "2", "restart", "workers"], &[])?;
    crate::unit_command(host, &record, &record.site.target()?, "restart", "workers", locks)
}

/// That the change of the second site is there, on the disk and in the firewall.
fn second_is_whole(host: &Machine) -> Result<()> {
    assert_eq!(registry::one(host, 2)?.unwrap().site.port, 9102);
    let front = host.config(&WebServer::Caddy.site_path("app-2"))?.unwrap();
    assert!(front.contains("new.example.com"));
    let rules = host.live_rules.borrow();
    assert!(rules.contains("skuid 1235 tcp dport != { 53, 5432, 9102 }"), "{rules}");
    assert!(host.not_loaded().is_empty());
    Ok(())
}

fn first_is_held(host: &Machine) -> Result<()> {
    others_go_on(host)?;
    ensure!(try_own_lock(host, 1)?.is_none(), "the site itself is free");
    configure_server(host, ProvisionRole::App, Ok((host.records()?, None)));
    let told = tuning_errors(host);
    ensure!(
        told.iter().all(|error| error.starts_with("site 1: A command")),
        "{told:?}"
    );
    Ok(())
}

#[test]
fn other_sites_go_on_while_a_worker_of_a_changed_site_ends() -> Result<()> {
    let changes: [fn(&mut SiteSpec); 2] = [|site| site.domain = "shop.example.org".into(), |site| site.workers = 1];
    for first in [at("shop.example.com"), php_spec(1)] {
        for change in changes {
            let host = two(first.clone())?;
            let mut site = first.clone();
            change(&mut site);
            host.meanwhile
                .set(Some(("try-restart app-1-web.service app-1-worker@1", first_is_held)));
            apply(&host, site.clone())?;
            assert!(host.meanwhile.take().is_none());
            second_is_whole(&host)?;
            let saved = saved(&host)?.site;
            assert_eq!((saved.domain, saved.workers), (site.domain, site.workers));
            assert!(!host.exists(&registry::restart_path(1))?);
        }
    }
    Ok(())
}

/// Until the app has left its old port, a new site could get that port and show the visitors this app.
#[test]
fn an_old_port_is_free_only_after_the_app_has_left_it() -> Result<()> {
    let host = two(at("shop.example.com"))?;
    let mut site = at("shop.example.com");
    site.port = 9101;
    host.meanwhile.set(Some(("try-restart app-1-web.service", |host| {
        others_wait(host)?;
        host.meanwhile
            .set(Some(("try-restart app-1-worker@1.service", others_go_on)));
        Ok(())
    })));
    apply(&host, site.clone())?;
    assert!(host.meanwhile.take().is_none());

    // The agent was killed before that restart, and the record has the new port already.
    host.cut_before_restart.set(true);
    site.port = 9201;
    assert!(apply(&host, site.clone()).is_err());
    host.steps.set(None);
    host.meanwhile.set(Some(("try-restart app-1-web.service", others_wait)));
    apply(&host, site)?;
    assert!(host.meanwhile.take().is_none());
    Ok(())
}

#[test]
fn other_sites_go_on_while_a_worker_of_a_removed_site_ends() -> Result<()> {
    for first in [at("shop.example.com"), php_spec(1)] {
        let host = two(first)?;
        host.meanwhile.set(Some((LAST_WORKERS, |host| {
            first_is_held(host)?;
            // Nobody gets what the first site still has, and nobody takes it for a site that works.
            let taken = SiteSpec {
                port: 8101,
                ..crate::tests::spec(2)
            };
            ensure!(
                apply(host, taken)
                    .unwrap_err()
                    .to_string()
                    .contains("conflicts with site 1")
            );
            ensure!(crate::registered(host, &host.records()?, 1).is_err());
            ensure!(registry::removal(host, 1, Some("owner-1"))?.begun);
            ensure!(host.exists(&WebServer::Caddy.site_path("app-1"))?);
            Ok(())
        })));
        remove(&host)?;
        assert!(host.meanwhile.take().is_none());
        second_is_whole(&host)?;
        assert!(!host.live_rules.borrow().contains("1236"));
        let left: Vec<_> = host
            .names("/var/lib/sokmo/sites")?
            .into_iter()
            .filter(|name| name.starts_with("1."))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        assert!(!host.files.borrow().keys().any(|path| path.contains("app-1")));
    }
    Ok(())
}

/// Their next command would be refused in the middle of the removal, so it waits for the end.
#[test]
fn a_removal_keeps_the_locks_when_another_site_needs_its_end() -> Result<()> {
    use sokmo_engine::visitors::{Answer, Visitors};
    let host = two(at("shop.example.com"))?;
    let visitors = Visitors {
        address: Some(Answer::Site { id: 1 }),
        domain: None,
    };
    host.save(crate::visitors::STATE, &serde_json::to_vec(&visitors)?)?;
    host.meanwhile.set(Some((LAST_WORKERS, others_wait)));
    remove(&host)?;
    assert!(host.meanwhile.take().is_none());

    let host = two(at("shop.example.com"))?;
    let shares = SiteSpec {
        share_with: Some("owner-1".into()),
        ..php_spec(3)
    };
    apply(&host, shares)?;
    host.meanwhile.set(Some((LAST_WORKERS, others_wait)));
    remove(&host)?;
    assert!(host.meanwhile.take().is_none());
    assert!(registry::one(&host, 3)?.is_some());
    Ok(())
}

/// The agent is killed, or the server starts again, also in the time without the locks.
#[test]
fn a_removal_that_lets_others_go_on_can_be_cut_off_anywhere() -> Result<()> {
    for steps in 0.. {
        let host = two(php_spec(1))?;
        host.steps.set(Some(steps));
        let done = remove(&host).is_ok();
        host.steps.set(None);
        others_go_on(&host)?;
        remove(&host)?;
        second_is_whole(&host)?;
        assert!(
            !host.files.borrow().keys().any(|path| path.contains("app-1")),
            "after {steps} steps"
        );
        if done {
            assert!(steps > 50, "{steps}");
            break;
        }
    }
    Ok(())
}

#[test]
fn an_app_that_did_not_leave_its_old_port_keeps_the_others_waiting() -> Result<()> {
    let host = two(at("shop.example.com"))?;
    let mut site = at("shop.example.com");
    site.port = 9101;
    let fails = |host: &Machine| {
        host.meanwhile
            .set(Some(("try-restart app-1-worker@1.service", others_wait)));
        bail!("did not stop")
    };
    host.meanwhile.set(Some(("try-restart app-1-web.service", fails)));
    let error = apply(&host, site).unwrap_err();
    assert_eq!(error.to_string(), "did not stop");
    assert!(host.meanwhile.take().is_none());

    // The record has the new port, and nobody knows whether the app has left the old one.
    assert!(host.exists(&registry::restart_path(1))?);
    host.meanwhile.set(Some((LAST_WORKERS, others_wait)));
    remove(&host)?;
    assert!(host.meanwhile.take().is_none());
    others_go_on(&host)?;
    second_is_whole(&host)
}

/// The web server can already have the new port then, and the record still the old one.
#[test]
fn a_change_that_was_cut_off_keeps_the_others_waiting() -> Result<()> {
    for removed in [true, false] {
        let host = two(at("shop.example.com"))?;
        let mut record = host.records()?.swap_remove(0);
        record.coming.clone_from(&record.installed);
        host.save(&registry::path(1), &serde_json::to_vec(&record)?)?;
        if removed {
            host.meanwhile.set(Some((LAST_WORKERS, others_wait)));
            remove(&host)?;
        } else {
            host.meanwhile.set(Some(("try-restart app-1-web.service", others_wait)));
            apply(&host, at("shop.example.com"))?;
        }
        assert!(host.meanwhile.take().is_none(), "removed: {removed}");
        others_go_on(&host)?;
    }
    Ok(())
}

/// Then the files are neither those of the record nor those that the change would write now.
#[test]
fn a_removal_keeps_the_locks_during_a_change_of_php_that_was_cut_off() -> Result<()> {
    let host = two(php_spec(1))?;
    host.save(&registry::changing(1), br#"{"php":"8.5"}"#)?;
    let mut next = php_spec(1);
    next.php = Some(sokmo_engine::php::PhpVersion::V8_5);
    let files = registry::render(&host, &next.target()?)?;
    host.install(&files.web.path, Some(&files.web.contents))?;
    host.meanwhile.set(Some((LAST_WORKERS, others_wait)));
    remove(&host)?;
    assert!(host.meanwhile.take().is_none());
    others_go_on(&host)?;
    second_is_whole(&host)
}

#[test]
fn a_site_that_is_being_removed_gets_no_protection() -> Result<()> {
    use sokmo_engine::protection::{Mode, Protection};
    let host = two(php_spec(1))?;
    host.meanwhile.set(Some((LAST_WORKERS, |host| {
        let before = host.files.borrow().clone();
        let settings = Protection {
            mode: Mode::On,
            ..Protection::default()
        };
        let refused = crate::protection::apply(host, 1, &settings, &host.records()?, None).unwrap_err();
        ensure!(refused.to_string() == "Site removal in progress", "{refused:#}");
        ensure!(*host.files.borrow() == before, "something was saved");
        Ok(())
    })));
    remove(&host)?;
    assert!(host.meanwhile.take().is_none());
    Ok(())
}
