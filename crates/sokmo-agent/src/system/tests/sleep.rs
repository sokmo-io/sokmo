use super::*;
use sokmo_engine::agent::SiteSpec;

fn server(spec: SiteSpec) -> Result<Machine> {
    let host = if spec.web_server == WebServer::Nginx {
        nginx_server()?
    } else {
        let host = Machine::default();
        host.php.set(true);
        host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
        host.install(CADDY, Some(OLD_CADDY))?;
        host
    };
    host.known.set(true);
    crate::apply(&host, spec, &[])?;
    host.stopped.borrow_mut().insert("app-1-artisan.service".into());
    host.deployed.set(true);
    host.calls.take();
    Ok(host)
}

fn sleeping() -> Result<Machine> {
    let host = server(php_spec(1))?;
    send(&host, "site sleep 1")?;
    host.calls.take();
    Ok(host)
}

fn stays_off(host: &Machine) {
    for call in host.calls.take() {
        if call.starts_with(SYSTEMCTL) && call.contains("app-1-") {
            assert!(
                !call.split_whitespace().any(|word| matches!(
                    word,
                    "start" | "enable" | "restart" | "try-restart" | "reload-or-restart" | "try-reload-or-restart"
                )),
                "{call}"
            );
        }
    }
    all_off(host);
}

fn site_units(host: &Machine) -> Vec<String> {
    let spec = saved(host).unwrap().site;
    let site = spec.target().unwrap();
    let mut units = vec![site.web_unit(), site.scheduler_timer(), site.scheduler_unit()];
    units.extend((1..=sokmo_engine::MAX_WORKERS).map(|n| format!("app-1-worker@{n}.service")));
    if let Some(socket) = site.socket_unit() {
        units.extend([socket, site.artisan_unit(), site.trial_unit()]);
    } else if spec.web_server == WebServer::Nginx {
        units.extend([site.hold_socket(), site.hold_unit()]);
    }
    units
}

fn all_off(host: &Machine) {
    for name in site_units(host) {
        assert_eq!(host.unit(&name), units::Unit::default(), "{name}");
    }
}

pub(super) fn awake(host: &Machine) {
    let spec = saved(host).unwrap().site;
    let site = spec.target().unwrap();
    let mut boot = site.app_units();
    boot.extend(site.socket_unit());
    boot.push(site.scheduler_timer());
    if site.php.is_none() && spec.web_server == WebServer::Nginx {
        boot.push(site.hold_socket());
    }
    for name in site_units(host) {
        let unit = host.unit(&name);
        assert_eq!(unit.enabled, boot.contains(&name), "{name}");
        assert_eq!(
            unit.active,
            unit.enabled && (host.deployed.get() || name.ends_with(".timer")),
            "{name}"
        );
    }
}

#[test]
fn sleep_can_be_cut_after_every_step() -> Result<()> {
    let running = || -> Result<Machine> {
        let host = server(php_spec(1))?;
        host.install("/run/app-1_trial.conf", Some("trial"))?;
        host.exec(SYSTEMCTL, &["start", "app-1_trial.service"])?;
        host.calls.take();
        Ok(host)
    };
    let whole = running()?;
    whole.steps.set(Some(usize::MAX));
    send(&whole, "site sleep 1")?;
    let steps = usize::MAX - whole.steps.take().unwrap();
    let mut recorded = false;
    for cut in 0..=steps {
        let host = running()?;
        host.steps.set(Some(cut));
        let result = send(&host, "site sleep 1");
        host.steps.set(None);
        assert_eq!(result.is_ok(), cut == steps, "cut after step {cut}");
        if recorded {
            assert!(!saved(&host)?.may_run());
            for name in site_units(&host) {
                assert!(!host.unit(&name).enabled, "{name} enabled after step {cut}");
            }
        } else if !saved(&host)?.may_run() {
            recorded = true;
            assert!(host.unit("app-1-web.service").enabled);
        }
        send(&host, "site sleep 1")?;
        assert!(!saved(&host)?.may_run());
        stays_off(&host);
    }
    assert!(recorded);
    Ok(())
}

#[test]
fn setup_keeps_sleep_even_with_new_workers() -> Result<()> {
    let host = sleeping()?;
    for workers in [2, 4] {
        let spec = SiteSpec { workers, ..php_spec(1) };
        crate::apply(&host, spec, &host.records()?)?;
        stays_off(&host);
        assert_eq!(saved(&host)?.site.workers, workers);
        assert!(!host.exists(&registry::restart_path(1))?);
        assert_eq!(serde_json::to_value(saved(&host)?)?["asleep"], true);
    }
    Ok(())
}

#[test]
fn an_update_and_a_pending_restart_leave_the_site_asleep() -> Result<()> {
    let host = sleeping()?;
    host.save(&registry::restart_path(1), b"owner-1")?;
    configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
    assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
    stays_off(&host);
    Ok(())
}

#[test]
fn php_repair_restores_the_files_without_starting_the_site() -> Result<()> {
    let host = sleeping()?;
    host.save(&registry::changing(1), br#"{"php":"8.5"}"#)?;
    crate::change::repair_all(&host)?;
    assert!(!host.exists(&registry::changing(1))?);
    stays_off(&host);
    Ok(())
}

#[test]
fn sleeping_sites_refuse_unit_starts_including_deploy_and_environment() -> Result<()> {
    let host = sleeping()?;
    for (verb, kind) in [
        ("start", "all"),
        ("restart", "workers"),
        ("restart", "environment"),
        ("reload", "web"),
        ("refresh", "web"),
    ] {
        let error = send(&host, &format!("unit 1 {verb} {kind}")).unwrap_err();
        assert_eq!(error.to_string(), "Wake this sleeping site first.");
    }
    send(&host, "unit 1 stop all")?;
    send(&host, "unit 1 is-active all")?;
    stays_off(&host);
    Ok(())
}

pub(super) fn run(host: &Machine, line: &str, owner: &str, data: &[u8]) -> Result<()> {
    let args: Vec<_> = line.split_whitespace().collect();
    let command = crate::site_command(&args).context("Unknown operation")?;
    let locks = command.locks(host, data)?.unwrap();
    command.on_site(host, Some(owner), data, locks)
}

pub(super) fn send(host: &Machine, line: &str) -> Result<()> {
    run(host, line, "owner-1", &[])
}

#[test]
fn only_three_release_tasks_reach_systemd_while_asleep() -> Result<()> {
    let host = sleeping()?;
    host.install(ENVIRONMENT, Some("APP_KEY=key"))?;
    for folder in ["current", "1111111aaaaaaa"] {
        for task in ["check", "optimize", "link"] {
            let line = format!("site release 1 {folder} {task}");
            assert_eq!(
                run(&host, &line, "other", &[]).unwrap_err().to_string(),
                crate::NUMBER_TAKEN
            );
            // The fake host stops at the call that would run the unit.
            assert_eq!(
                send(&host, &line).unwrap_err().to_string(),
                "Unexpected /usr/bin/systemd-run",
                "{line}"
            );
            assert!(!saved(&host)?.may_run());
        }
    }
    stays_off(&host);
    Ok(())
}

const ENVIRONMENT: &str = "/home/shop/app-1/shared/.env";

#[test]
fn a_sleeping_site_says_when_a_release_task_has_nothing_to_work_with() -> Result<()> {
    let said = |host: &Machine, folder: &str, task: &str| {
        let line = format!("site release 1 {folder} {task}");
        send(host, &line).map_err(|error| error.to_string())
    };
    const RUNS: &str = "Unexpected /usr/bin/systemd-run";
    const NO_RELEASE: &str = "The site has no release yet.";
    const NO_ENVIRONMENT: &str = "The site has no shared/.env file yet.";
    let host = sleeping()?;
    for task in ["optimize", "link"] {
        host.install(ENVIRONMENT, None)?;
        for folder in ["current", "1111111aaaaaaa"] {
            assert_eq!(said(&host, folder, task), Err(NO_ENVIRONMENT.into()));
        }
        host.install(ENVIRONMENT, Some("APP_KEY=key"))?;
        assert_eq!(said(&host, "current", task), Err(RUNS.into()));
        host.deployed.set(false);
        assert_eq!(said(&host, "current", task), Err(NO_RELEASE.into()));
        assert_eq!(said(&host, "1111111aaaaaaa", task), Err(RUNS.into()));
        host.deployed.set(true);
    }
    // Neither of the two changes for `check`, nor for a site that is awake.
    host.install(ENVIRONMENT, None)?;
    assert_eq!(said(&host, "current", "check"), Err(RUNS.into()));
    host.deployed.set(false);
    assert_eq!(said(&host, "current", "check"), Ok(()));
    stays_off(&host);
    send(&host, "site wake 1")?;
    for task in ["optimize", "link"] {
        assert_eq!(said(&host, "current", task), Ok(()));
        assert_eq!(said(&host, "1111111aaaaaaa", task), Err(RUNS.into()));
    }
    Ok(())
}

#[test]
fn deploy_steps_refuse_a_sleeping_site_before_the_trial_or_task() -> Result<()> {
    let host = sleeping()?;
    for line in [
        "site try 1 1111111aaaaaaa /up",
        "site release 1 current migrate",
        "site release 1 1111111aaaaaaa interrupt",
        "site release 1 current unknown",
        "site command 1 current",
    ] {
        assert_eq!(
            send(&host, line).unwrap_err().to_string(),
            "Wake this sleeping site first."
        );
    }
    let error = run(
        &host,
        "site command 1 1111111aaaaaaa",
        "owner-1",
        b"php artisan optimize",
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "Wake this sleeping site first.");
    assert!(!host.exists(&registry::deploying(1))?);
    stays_off(&host);
    Ok(())
}

#[test]
fn sleep_disables_every_way_in_and_keeps_the_site() -> Result<()> {
    for spec in [
        php_spec(1),
        SiteSpec {
            web_server: WebServer::Nginx,
            ..at("shop.example.com")
        },
    ] {
        let php = spec.php.is_some();
        let host = server(spec)?;
        let before = host.files.borrow().clone();
        serde_json::from_str::<horizon::OldRecord>(&before[&registry::path(1)])?;
        send(&host, "site sleep 1")?;
        let calls = host.calls.take().join("\n");
        let at = |what: &str| calls.find(what).unwrap_or_else(|| panic!("missing {what} in {calls}"));
        let disable = at("disable app-1-scheduler.timer");
        assert_eq!(calls.matches("systemctl disable").count(), 1);
        assert!(!calls.contains("--now"));
        let timer = at("stop app-1-scheduler.timer");
        assert!(disable < timer);
        assert!(at("write /var/lib/sokmo/sites/1.json") < disable);
        assert!(timer < at("stop app-1-scheduler.service"));
        let socket = if php {
            at("kill --kill-whom=all --signal=KILL app-1-scheduler.service");
            at("stop app-1-artisan.service");
            "web"
        } else {
            "hold"
        };
        assert!(at(&format!("stop app-1-{socket}.socket")) < at("stop app-1-web.service"));
        at("stop app-1-worker@1.service app-1-worker@2.service");
        assert!(!calls.contains("redis") && !calls.contains("reload caddy") && !calls.contains("reload nginx"));
        all_off(&host);
        let mut after = host.files.borrow().clone();
        let saved = after.remove(&registry::path(1)).unwrap();
        assert!(serde_json::from_str::<horizon::OldRecord>(&saved).is_err());
        after.insert(registry::path(1), before[&registry::path(1)].clone());
        assert_eq!(after, before);
        send(&host, "site sleep 1")?;
        assert_eq!(host.config(&registry::path(1))?.unwrap(), saved);
        stays_off(&host);
        send(&host, "site wake 1")?;
        let calls = host.calls.take().join("\n");
        assert!(calls.contains("enable --now app-1-scheduler.timer"));
        assert!(php || calls.contains("enable --now app-1-hold.socket"));
        assert!(calls.contains("start app-1-web.service app-1-worker@1.service app-1-worker@2.service"));
        assert_eq!(*host.files.borrow(), before);
        awake(&host);
        send(&host, "site wake 1")?;
        assert!(!host.calls.take().iter().any(|call| call.contains("systemctl start")));
    }
    Ok(())
}

#[test]
fn wake_follows_the_latest_workers_and_waits_for_a_first_release() -> Result<()> {
    for horizon in [false, true] {
        let host = sleeping()?;
        let site = SiteSpec {
            horizon,
            workers: 3,
            ..php_spec(1)
        };
        crate::apply(&host, site, &host.records()?)?;
        stays_off(&host);
        send(&host, "site wake 1")?;
        let calls = host.calls.take().join("\n");
        assert!(
            calls.contains("enable app-1-web.socket app-1-web.service app-1-worker@1.service"),
            "{calls}"
        );
        let start = calls
            .lines()
            .find(|line| line.contains(" start app-1-web.service"))
            .unwrap();
        assert!(start.contains("worker@1"));
        assert_eq!(start.contains("worker@3"), !horizon);
        awake(&host);
    }
    let host = sleeping()?;
    host.deployed.set(false);
    send(&host, "site wake 1")?;
    awake(&host);
    assert!(!host.calls.take().join("\n").contains(" start app-1-web"));
    Ok(())
}

#[test]
fn sleep_and_wake_can_finish_after_a_cut() -> Result<()> {
    let host = server(php_spec(1))?;
    for (line, fails) in [
        ("site sleep 1", "stop app-1-web.socket"),
        ("site wake 1", "start app-1-web.service"),
    ] {
        host.reject.set(fails);
        assert!(send(&host, line).unwrap_err().to_string().contains(fails));
        assert_eq!(serde_json::to_value(saved(&host)?)?["asleep"], true);
        if line == "site wake 1" {
            all_off(&host);
        }
        host.reject.set("");
        host.calls.take();
        send(&host, line)?;
        assert!(host.calls.take().join("\n").contains(fails));
    }
    awake(&host);
    Ok(())
}

#[test]
fn sleep_and_wake_check_owner_input_and_removal() -> Result<()> {
    let host = server(php_spec(1))?;
    for line in ["site sleep 1", "site wake 1"] {
        assert_eq!(
            run(&host, line, "other", &[]).unwrap_err().to_string(),
            crate::NUMBER_TAKEN
        );
        assert_eq!(
            run(&host, line, "owner-1", b"x").unwrap_err().to_string(),
            "Unexpected input"
        );
        host.save(&registry::removing(1), b"timer")?;
        assert_eq!(send(&host, line).unwrap_err().to_string(), "Site removal in progress");
        host.install(&registry::removing(1), None)?;
    }
    assert!(!host.calls.take().join("\n").contains("disable "));
    Ok(())
}

#[test]
fn a_failed_record_write_never_claims_a_wake_or_stops_an_awake_site() -> Result<()> {
    let host = server(php_spec(1))?;
    host.full.set(true);
    assert!(send(&host, "site sleep 1").is_err());
    assert!(host.unit("app-1-scheduler.timer").active);
    host.full.set(false);
    send(&host, "site sleep 1")?;
    host.full.set(true);
    assert!(send(&host, "site wake 1").is_err());
    all_off(&host);
    host.full.set(false);
    host.unsynced.set("/var/lib/sokmo/sites/1.json");
    assert!(send(&host, "site wake 1").is_err());
    host.unsynced.set("");
    send(&host, "site wake 1")?;
    awake(&host);
    Ok(())
}

#[test]
fn configure_only_disables_after_an_interrupted_sleep() -> Result<()> {
    let host = interrupted_sleep()?;
    configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
    assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
    only_disabled(&host)
}

#[test]
fn setup_waits_until_an_interrupted_sleep_has_finished() -> Result<()> {
    let host = interrupted_sleep()?;
    let mut spec = php_spec(1);
    spec.port += 1000;
    let before = host.files.borrow().clone();
    let error = crate::apply(&host, spec.clone(), &host.records()?).unwrap_err();
    assert!(error.to_string().contains("sleep again first"), "{error}");
    assert!(before == *host.files.borrow());
    send(&host, "site sleep 1")?;
    crate::apply(&host, spec, &host.records()?)?;
    stays_off(&host);
    Ok(())
}

#[test]
fn sleep_waits_until_the_server_has_switched_to_the_agent() -> Result<()> {
    let host = server(php_spec(1))?;
    let grant = format!("1:{}\n", saved(&host)?.site.owner);
    host.install(registry::IMPORTS, Some(&grant))?;
    let error = send(&host, "site sleep 1").unwrap_err();
    assert!(error.to_string().contains("still switching"), "{error}");
    assert!(saved(&host)?.may_run());
    host.install(registry::IMPORTS, None)?;
    send(&host, "site sleep 1")?;
    stays_off(&host);
    Ok(())
}

#[test]
fn wake_waits_until_an_interrupted_sleep_has_finished() -> Result<()> {
    let host = interrupted_sleep()?;
    let error = send(&host, "site wake 1").unwrap_err();
    assert!(error.to_string().contains("sleep again first"), "{error}");
    assert!(!saved(&host)?.may_run());
    send(&host, "site sleep 1")?;
    send(&host, "site wake 1")?;
    awake(&host);
    Ok(())
}

#[test]
fn setup_waits_for_the_scheduler_and_the_socket_too() -> Result<()> {
    for name in ["app-1-scheduler.timer", "app-1-scheduler.service", "app-1-web.socket"] {
        let host = sleeping()?;
        host.exec(SYSTEMCTL, &["start", name])?;
        let error = crate::apply(&host, php_spec(1), &host.records()?).unwrap_err();
        assert!(error.to_string().contains("sleep again first"), "{name}: {error}");
    }
    Ok(())
}

#[test]
fn sleep_keeps_the_others_waiting_while_the_app_holds_its_old_port() -> Result<()> {
    let host = server(php_spec(1))?;
    let note = &registry::restart_path(1);
    host.install(note, Some(&saved(&host)?.site.owner))?;
    host.power.set(Some(1));
    assert!(send(&host, "site sleep 1").is_err());
    host.power.set(None);
    configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
    assert!(host.exists(note)?);
    host.meanwhile.set(Some(("stop app-1-scheduler.service", |host| {
        assert!(crate::host::try_site_locks(host)?.is_none());
        Ok(())
    })));
    send(&host, "site sleep 1")?;
    assert!(host.meanwhile.take().is_none());
    assert!(!host.exists(note)?);
    Ok(())
}

#[test]
fn sleep_waits_for_a_deploy_between_two_commands() -> Result<()> {
    let host = server(php_spec(1))?;
    let soon = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs()
        + 60;
    host.install(&registry::deploying(1), Some(&soon.to_string()))?;
    assert!(send(&host, "site sleep 1").is_err());
    assert!(saved(&host)?.may_run());
    host.install(&registry::deploying(1), Some("1"))?;
    send(&host, "site sleep 1")
}

#[test]
fn sleep_waits_for_a_running_release_task() -> Result<()> {
    let host = server(php_spec(1))?;
    host.exec(SYSTEMCTL, &["start", "app-1-artisan.service"])?;
    let error = send(&host, "site sleep 1").unwrap_err();
    assert!(error.to_string().contains("is running"), "{error}");
    assert!(saved(&host)?.may_run());
    let web = host.unit("app-1-web.service");
    assert!(web.enabled && web.active);
    host.exec(SYSTEMCTL, &["stop", "app-1-artisan.service"])?;
    host.calls.take();
    send(&host, "site sleep 1")?;
    stays_off(&host);
    Ok(())
}

#[test]
fn sleeping_again_waits_for_a_release_task_that_runs_while_asleep() -> Result<()> {
    let host = sleeping()?;
    host.exec(SYSTEMCTL, &["start", "app-1-artisan.service"])?;
    let error = send(&host, "site sleep 1").unwrap_err();
    assert!(error.to_string().contains("is running"), "{error}");
    assert!(host.unit("app-1-artisan.service").active);
    host.exec(SYSTEMCTL, &["stop", "app-1-artisan.service"])?;
    // A task has just ended. Nothing of the site can begin now, so finishing a sleep need not wait.
    crate::change::deploy_goes_on(&host, 1, crate::change::BETWEEN_COMMANDS)?;
    host.calls.take();
    send(&host, "site sleep 1")?;
    stays_off(&host);
    Ok(())
}

fn interrupted_sleep() -> Result<Machine> {
    let host = server(php_spec(1))?;
    host.power.set(Some(1));
    assert!(send(&host, "site sleep 1").is_err());
    host.power.set(None);
    assert!(!saved(&host)?.may_run());
    host.calls.take();
    Ok(host)
}

fn only_disabled(host: &Machine) -> Result<()> {
    let calls = host.calls.take();
    let mut site = calls
        .iter()
        .filter(|call| call.starts_with(SYSTEMCTL) && call.contains("app-1-"));
    let disable = site.next().context("missing disable")?;
    assert!(disable.contains(" disable ") && !disable.contains("--now"), "{disable}");
    assert_eq!(site.next(), None);
    for name in site_units(host) {
        let unit = host.unit(&name);
        assert!(!unit.enabled, "{name} still enabled");
    }
    assert!(host.unit("app-1-worker@2.service").active);
    send(host, "site sleep 1")?;
    stays_off(host);
    Ok(())
}

#[test]
fn sleep_disables_only_installed_units() -> Result<()> {
    let host = server(php_spec(1))?;
    let mut record = saved(&host)?;
    record.coming = record.installed.clone();
    record.save(&host)?;
    let files = registry::render(&host, &record.site.target()?)?;
    for file in [files.web, files.worker, files.timer] {
        host.install(&file.path, None)?;
    }
    send(&host, "site sleep 1")?;
    let calls = host.calls.take();
    let disabled: Vec<_> = calls
        .iter()
        .filter_map(|call| call.strip_prefix("/usr/bin/systemctl disable "))
        .collect();
    assert_eq!(disabled, ["app-1-web.socket"]);
    Ok(())
}

#[test]
fn wake_requires_setup_to_finish_first() -> Result<()> {
    let mut spec = at("shop.example.com");
    let host = server(spec.clone())?;
    send(&host, "site sleep 1")?;
    spec.port += 1;
    host.power.set(Some(5));
    assert!(crate::apply(&host, spec.clone(), &host.records()?).is_err());
    host.power.set(None);
    let record = saved(&host)?;
    assert!(!record.coming.is_empty());
    let web = "/etc/systemd/system/app-1-web.service";
    assert_eq!(host.config(web)?.as_ref(), record.coming.get(web));
    assert_ne!(record.installed[web], record.coming[web]);
    let front = WebServer::Caddy.site_path("app-1");
    assert_eq!(host.config(&front)?.as_ref(), record.installed.get(&front));
    host.calls.take();
    let error = send(&host, "site wake 1").unwrap_err();
    assert_eq!(
        error.to_string(),
        "Setup was interrupted, so set this site up again first."
    );
    stays_off(&host);
    crate::apply(&host, spec, &host.records()?)?;
    send(&host, "site wake 1")?;
    assert!(saved(&host)?.may_run());
    awake(&host);
    Ok(())
}

#[test]
fn a_failed_wake_releases_shared_locks_before_stopping() -> Result<()> {
    let host = sleeping()?;
    host.full.set(true);
    host.meanwhile.set(Some(("stop app-1-scheduler.service", |host| {
        assert!(crate::host::try_own_lock(host, 1)?.is_none());
        assert!(crate::host::try_site_locks(host)?.is_some());
        Ok(())
    })));
    assert!(send(&host, "site wake 1").is_err());
    assert!(host.meanwhile.take().is_none());
    all_off(&host);
    Ok(())
}

#[test]
fn a_sleeping_site_keeps_its_names_and_lets_others_go_on() -> Result<()> {
    let host = server(php_spec(1))?;
    host.meanwhile.set(Some(("stop app-1-worker@1.service", |host| {
        assert!(crate::host::try_own_lock(host, 1)?.is_none());
        assert!(crate::host::try_site_locks(host)?.is_some());
        let other = crate::tests::spec(2);
        let records = registry::for_apply(host, &other)?;
        assert_eq!(records.len(), 1);
        registry::validate(&other, &records, None)?;
        let taken = SiteSpec {
            port: records[0].site.port,
            ..other
        };
        assert!(registry::validate(&taken, &records, None).is_err());
        Ok(())
    })));
    send(&host, "site sleep 1")?;
    assert!(host.meanwhile.take().is_none());
    Ok(())
}

#[test]
fn sleep_never_leaves_an_old_cron_job_running_unnoticed() {
    let (host, _) = upgrade();
    let before = host.files.borrow().clone();
    assert_eq!(
        send(&host, "site sleep 1").unwrap_err().to_string(),
        "This site still uses cron. Set it up again first."
    );
    assert_eq!(*host.files.borrow(), before);
}
