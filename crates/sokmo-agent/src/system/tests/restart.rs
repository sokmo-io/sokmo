use super::*;

#[test]
fn a_failed_site_change_keeps_all_four_workers() -> Result<()> {
    let host = Machine::default();
    let mut site = at("shop.example.com");
    site.workers = 4;
    crate::apply(&host, site.clone(), &[])?;
    host.four_workers.set(true);
    host.calls.take();

    site.workers = 1;
    site.aliases.push("store.example.com".into());
    host.reject.set("reload caddy");
    let error = crate::apply(&host, site.clone(), &[saved(&host)?]).unwrap_err();
    assert!(error.to_string().contains("reload caddy"), "{error:#}");
    assert_eq!(saved(&host)?.site.workers, 4);
    let stopped = host
        .calls
        .take()
        .into_iter()
        .find(|call| call.contains("disable --now"));
    assert_eq!(stopped, None);
    host.reject.set("");
    crate::apply(&host, site, &[saved(&host)?])?;
    assert!(unit_calls(&host).iter().any(|call| call == THREE_TOO_MANY));
    Ok(())
}

fn interrupted_port_change() -> Result<Machine> {
    let host = Machine::default();
    host.known.set(true);
    host.install(CADDY, Some(OLD_CADDY))?;
    let mut site = at("shop.example.com");
    crate::apply(&host, site.clone(), &[])?;
    host.calls.take();
    site.port += 1;
    host.cut_before_restart.set(true);
    let error = crate::apply(&host, site.clone(), &host.records()?).unwrap_err();
    assert_eq!(error.to_string(), "cut off");
    host.steps.set(None);
    assert_eq!(saved(&host)?.site.port, site.port);
    assert!(host.calls.take().iter().any(|call| call.contains("reload caddy")));
    Ok(host)
}

fn configure_after_change(host: &Machine) -> Result<()> {
    configure_server(host, ProvisionRole::AppDatabase, Ok((host.records()?, None)));
    assert!(tuning_errors(host).is_empty(), "{:?}", tuning_errors(host));
    Ok(())
}

fn app_restarts(host: &Machine) -> usize {
    let calls = host.calls.borrow();
    assert!(!calls.iter().any(|call| call.contains("systemctl start app-1-web")));
    calls
        .iter()
        .filter(|call| call.contains("try-restart app-1-web"))
        .count()
}

#[test]
fn configure_restarts_the_app_after_an_interrupted_port_change() -> Result<()> {
    let host = interrupted_port_change()?;
    configure_after_change(&host)?;
    assert_eq!(app_restarts(&host), 1);
    Ok(())
}

#[test]
fn configuring_twice_after_an_interrupted_port_change_restarts_only_once() -> Result<()> {
    let host = interrupted_port_change()?;
    configure_after_change(&host)?;
    configure_after_change(&host)?;
    assert_eq!(app_restarts(&host), 1);
    Ok(())
}

#[test]
fn a_second_site_change_restarts_once_with_the_latest_port() -> Result<()> {
    let host = interrupted_port_change()?;
    let mut site = saved(&host)?.site;
    site.port += 1;
    crate::apply(&host, site.clone(), &host.records()?)?;
    assert_eq!(saved(&host)?.site.port, site.port);
    assert_eq!(app_restarts(&host), 1);
    configure_after_change(&host)?;
    assert_eq!(app_restarts(&host), 1);
    Ok(())
}

#[test]
fn a_failed_second_site_change_keeps_the_first_restart() -> Result<()> {
    let host = interrupted_port_change()?;
    let mut site = saved(&host)?.site;
    site.port += 1;
    host.full.set(true);
    assert!(crate::apply(&host, site, &host.records()?).is_err());
    host.full.set(false);
    configure_after_change(&host)?;
    assert_eq!(app_restarts(&host), 1);
    Ok(())
}

#[test]
fn a_failed_restart_after_a_port_change_is_tried_again() -> Result<()> {
    let host = interrupted_port_change()?;
    host.reject.set("try-restart");
    configure_server(&host, ProvisionRole::AppDatabase, Ok((host.records()?, None)));
    assert!(!tuning_errors(&host).is_empty());
    host.reject.set("");
    host.calls.take();
    configure_after_change(&host)?;
    assert_eq!(app_restarts(&host), 1);
    Ok(())
}

fn unit_command(host: &Machine, verb: &str, kind: &str) -> Result<()> {
    let records = host.records()?;
    let (own, locks) = crate::command_locks(host, &["unit", "1", verb, kind], &[])?;
    let site = records[0].site.target()?;
    crate::unit_command(host, &records[0], &site, verb, kind, locks)?;
    drop(own);
    Ok(())
}

/// The calls that start, stop or restart units of the app.
fn unit_calls(host: &Machine) -> Vec<String> {
    let verbs = [
        "start",
        "stop",
        "restart",
        "try-restart",
        "disable",
        "reload-or-restart",
    ];
    let calls = host.calls.take().into_iter();
    calls
        .filter_map(|call| call.strip_prefix(SYSTEMCTL).map(|rest| rest.trim().to_owned()))
        .filter(|call| verbs.iter().any(|verb| call.starts_with(&format!("{verb} "))))
        .collect()
}

#[test]
fn a_deploy_or_stop_after_a_port_change_leaves_no_restart_for_configure() -> Result<()> {
    for (verb, kind) in [("restart", "all"), ("stop", "all"), ("restart", "environment")] {
        let host = interrupted_port_change()?;
        unit_command(&host, verb, kind)?;
        assert!(!host.exists(&registry::restart_path(1))?);
        configure_after_change(&host)?;
        assert_eq!(app_restarts(&host), 0);
        let command = format!("{SYSTEMCTL} {verb} app-1-web.service");
        assert_eq!(
            host.calls.borrow().iter().filter(|c| c.starts_with(&command)).count(),
            1
        );
    }
    Ok(())
}

#[test]
fn a_command_that_fails_leaves_the_restart_for_the_next_one() -> Result<()> {
    let host = interrupted_port_change()?;
    host.reject.set("systemctl restart app-1-web");
    assert!(unit_command(&host, "restart", "all").is_err());
    host.reject.set("");
    assert!(host.exists(&registry::restart_path(1))?);
    Ok(())
}

#[test]
fn the_next_command_after_a_port_change_finishes_the_restart() -> Result<()> {
    let host = interrupted_port_change()?;
    unit_command(&host, "is-active", "all")?;
    assert_eq!(app_restarts(&host), 0);
    unit_command(&host, "restart", "workers")?;
    assert_eq!(app_restarts(&host), 1);
    configure_after_change(&host)?;
    assert_eq!(app_restarts(&host), 1);
    Ok(())
}

/// The other sites wait for the locks, and an app can take minutes.
#[test]
fn an_owed_restart_does_not_hold_up_other_sites() -> Result<()> {
    let host = interrupted_port_change()?;
    let records = host.records()?;
    let (_own, locks) = crate::command_locks(&host, &["unit", "1", "restart", "workers"], &[])?;
    crate::unit_command(
        &host,
        &records[0],
        &records[0].site.target()?,
        "restart",
        "workers",
        locks,
    )?;
    assert_eq!(app_restarts(&host), 1);
    assert!(!host.others_waited.get());
    Ok(())
}

/// A new file of the web unit needs more than the reload that PHP gets for its environment.
#[test]
fn a_new_environment_of_php_does_not_replace_the_owed_restart() -> Result<()> {
    let host = Machine::default();
    host.known.set(true);
    host.php.set(true);
    host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
    host.install(CADDY, Some(OLD_CADDY))?;
    crate::apply(&host, php_spec(1), &[])?;
    host.cut_before_restart.set(true);
    assert!(crate::apply(&host, php_spec(1), &host.records()?).is_err());
    host.steps.set(None);
    host.calls.take();
    unit_command(&host, "restart", "environment")?;
    assert_eq!(app_restarts(&host), 1);
    assert!(!host.exists(&registry::restart_path(1))?);
    Ok(())
}

/// The deploy that repairs the app begins with such a command.
#[test]
fn an_app_that_does_not_restart_holds_up_no_other_command() -> Result<()> {
    let host = interrupted_port_change()?;
    host.reject.set("try-restart");
    unit_command(&host, "restart", "workers")?;
    host.reject.set("");
    assert!(host.exists(&registry::restart_path(1))?);
    Ok(())
}

/// Nothing else tells the panel to run `configure` again.
#[test]
fn the_panel_hears_of_a_restart_that_is_owed() -> Result<()> {
    let host = interrupted_port_change()?;
    configure_after_change(&host)?;
    host.save(&registry::restart_path(1), host.records()?[0].site.owner.as_bytes())?;
    let told = ["site 1: the app did not restart after the last change"];
    assert_eq!(tuning_errors(&host), told);
    let own = try_own_lock(&host, 1)?;
    assert!(tuning_errors(&host).is_empty(), "a change goes on");
    drop(own);
    host.save(&registry::restart_path(1), b"somebody-else")?;
    assert!(tuning_errors(&host).is_empty(), "the note of an older site");
    Ok(())
}

/// From four workers to one, or back, and the agent is killed before the restart.
fn interrupted_workers(from: u8, to: u8) -> Result<Machine> {
    let host = Machine::default();
    host.known.set(true);
    host.install(CADDY, Some(OLD_CADDY))?;
    let mut site = at("shop.example.com");
    site.workers = from;
    crate::apply(&host, site.clone(), &[])?;
    host.four_workers.set(from == 4);
    site.workers = to;
    host.cut_before_restart.set(true);
    assert!(crate::apply(&host, site, &host.records()?).is_err());
    host.steps.set(None);
    host.calls.take();
    Ok(host)
}

const THREE_TOO_MANY: &str = "disable --now app-1-worker@2.service app-1-worker@3.service app-1-worker@4.service";

#[test]
fn workers_that_are_too_many_end_with_the_restart_that_was_cut_off() -> Result<()> {
    for (verb, kind) in [
        ("stop", "all"),
        ("restart", "all"),
        ("restart", "workers"),
        ("restart", "environment"),
    ] {
        let host = interrupted_workers(4, 1)?;
        unit_command(&host, verb, kind)?;
        let calls = unit_calls(&host);
        assert!(
            calls.iter().any(|call| call == THREE_TOO_MANY),
            "{verb} {kind}: {calls:?}"
        );
    }
    let host = interrupted_workers(4, 1)?;
    configure_after_change(&host)?;
    assert!(unit_calls(&host).iter().any(|call| call == THREE_TOO_MANY));
    Ok(())
}

#[test]
fn workers_that_are_too_many_end_although_the_app_does_not_restart() -> Result<()> {
    let host = Machine::default();
    let mut site = at("shop.example.com");
    site.workers = 4;
    crate::apply(&host, site.clone(), &[])?;
    host.four_workers.set(true);
    host.calls.take();
    site.workers = 1;
    host.reject.set("try-restart");
    let error = crate::apply(&host, site, &[saved(&host)?]).unwrap_err();
    assert!(error.to_string().contains("try-restart"), "{error:#}");
    assert!(unit_calls(&host).iter().any(|call| call == THREE_TOO_MANY));
    assert!(host.exists(&registry::restart_path(1))?);
    Ok(())
}

#[test]
fn workers_that_were_added_start_with_the_restart_that_was_cut_off() -> Result<()> {
    let host = interrupted_workers(1, 4)?;
    configure_after_change(&host)?;
    let added = "start app-1-worker@1.service app-1-worker@2.service app-1-worker@3.service app-1-worker@4.service";
    let calls = unit_calls(&host);
    assert!(calls.iter().any(|call| call == added), "{calls:?}");
    Ok(())
}

/// The settings and the files of the site go back together, or the panel says that a limit is off while it is on.
#[test]
fn an_app_that_does_not_restart_does_not_undo_half_of_the_protection() -> Result<()> {
    let host = nginx_server()?;
    host.known.set(true);
    let mut spec = php_spec(1);
    spec.web_server = WebServer::Nginx;
    crate::apply(&host, spec.clone(), &[])?;
    host.cut_before_restart.set(true);
    assert!(crate::apply(&host, spec, &host.records()?).is_err());
    host.steps.set(None);
    host.reject.set("try-restart");
    crate::protection::apply(&host, 1, &protected::all_on(), &host.records()?, None)?;
    host.reject.set("");
    assert!(host.exists("/var/lib/sokmo/sites/1.protection")?);
    assert!(
        host.config(&WebServer::Nginx.site_path("app-1"))?
            .unwrap()
            .contains("limit_req")
    );
    assert!(host.exists(&registry::restart_path(1))?);
    Ok(())
}

#[test]
fn removing_a_site_after_a_port_change_forgets_the_restart() -> Result<()> {
    let host = interrupted_port_change()?;
    crate::remove_site(&host, &host.records()?, 1, crate::removal::When::Always, None, None)?;
    assert!(!host.exists(&registry::restart_path(1))?);
    assert_eq!(app_restarts(&host), 0);
    Ok(())
}
