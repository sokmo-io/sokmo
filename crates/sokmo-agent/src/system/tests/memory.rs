use super::*;

#[test]
fn the_sites_slice_leaves_panel_memory_only_when_its_unit_is_here() -> Result<()> {
    let host = Machine {
        memory: Some("MemTotal: 2010112 kB"),
        ..Machine::default()
    };
    for (unit, high, max) in [(None, 1190, 1323), (Some("[Service]"), 960, 1067)] {
        host.install("/etc/systemd/system/sokmo-web.service", unit)?;
        limit_sites(&host)?;
        assert_eq!(
            host.config(SLICE)?.unwrap(),
            format!("[Slice]\nMemoryHigh={high}M\nMemoryMax={max}M\n")
        );
    }
    Ok(())
}

#[test]
fn a_cut_after_a_php_site_came_or_went_leaves_word_to_share_the_memory() -> Result<()> {
    let host = Machine::default();
    host.php.set(true);
    host.known.set(true);
    let mark = "/var/lib/sokmo/php-memory-left";
    let marked_before = |change: &str| {
        let calls = host.calls.take();
        let at = |text: &str| calls.iter().position(|call| call == text);
        let first = at(&format!("write {mark}"));
        assert!(first.is_some() && first < at(change), "{calls:#?}");
    };
    crate::apply(&host, php_spec(1), &[])?;
    marked_before(&format!("write {}", registry::path(1)));
    assert!(!host.exists(mark)?, "all is done");
    let record = registry::one(&host, 1)?.unwrap();
    crate::apply(&host, php_spec(1), std::slice::from_ref(&record))?;
    assert!(!host.calls.take().iter().any(|call| call.contains(mark)));
    crate::unregister(&host, &[record], 1, false)?;
    // The last of these takes the record away.
    marked_before(&format!("write {}", registry::path(1)));
    assert!(!host.exists(mark)?, "all is done");
    Ok(())
}

#[test]
fn a_new_php_site_leaves_nothing_to_share_unless_another_site_is_busy() -> Result<()> {
    let mark = "/var/lib/sokmo/php-memory-left";
    for busy in [false, true] {
        let host = Machine::default();
        host.php.set(true);
        host.known.set(true);
        // The command has the lock of its own site.
        let first = crate::host::own_lock(&host, 1)?;
        crate::apply(&host, php_spec(1), &[])?;
        assert!(!host.exists(mark)?, "the only site");
        let _still_works = busy.then_some(first);
        let _own = crate::host::own_lock(&host, 2)?;
        let mut second = php_spec(2);
        second.share_with = Some("owner-1".into());
        crate::apply(&host, second, &host.records()?)?;
        assert_eq!(host.exists(mark)?, busy, "the second site");
    }
    Ok(())
}

const LEFT: &str = "/var/lib/sokmo/php-memory-left";
const FIRST: &str = "/run/app-1-web/status.sock";
const SECOND: &str = "/run/app-2-web/status.sock";
const RELOAD: &str = "try-reload-or-restart app-1-web.service";

fn two_sites() -> Result<Machine> {
    let host = Machine {
        memory: Some("MemTotal: 979968 kB"),
        ..Machine::default()
    };
    host.php.set(true);
    host.known.set(true);
    crate::apply(&host, php_spec(1), &[])?;
    add(&host, 2)?;
    assert!(host.config(POOL)?.unwrap().contains("pm = static"));
    host.calls.take();
    Ok(host)
}

fn add(host: &Machine, id: u64) -> Result<()> {
    let mut site = php_spec(id);
    site.share_with = Some("owner-1".into());
    crate::apply(host, site, &host.records()?)?;
    Ok(())
}

fn active(host: &Machine, socket: &str, processes: u64) {
    let status = serde_json::json!({
        "process manager": "static", "start time": 1, "active processes": processes,
        "total processes": 4, "max active processes": 4,
    });
    host.files.borrow_mut().insert(socket.into(), status.to_string());
}

fn reloaded(host: &Machine) -> bool {
    host.calls.borrow().iter().any(|call| call.ends_with(RELOAD))
}

#[test]
fn a_third_site_waits_for_a_request_on_the_first() -> Result<()> {
    let host = two_sites()?;
    active(&host, FIRST, 1);
    active(&host, SECOND, 0);
    add(&host, 3)?;
    assert!(!reloaded(&host));
    assert!(host.status_time.get() <= crate::usage::STATUS);
    assert!(host.exists(LEFT)?);
    assert!(host.config(POOL)?.unwrap().contains("pm = static"));
    assert!(registry::one(&host, 1)?.unwrap().coming.is_empty());
    let calls = host.calls.take().join("\n");
    assert!(calls.contains("try-reload-or-restart app-2-web.service"));
    assert!(!calls.contains("app-3-web/status.sock"));

    active(&host, FIRST, 0);
    crate::change::share_left(&host)?;
    assert!(reloaded(&host));
    assert!(host.config(POOL)?.unwrap().contains("pm = ondemand"));
    assert!(!host.exists(LEFT)?);
    Ok(())
}

#[test]
fn a_site_with_requests_reloads_on_the_third_try() -> Result<()> {
    let host = two_sites()?;
    active(&host, FIRST, 1);
    active(&host, SECOND, 1);
    let lock = crate::host::own_lock(&host, 2)?;
    add(&host, 3)?;
    assert!(!reloaded(&host));
    drop(lock);
    for _ in 0..2 {
        // Another change marks the work again before the next count.
        crate::change::will_share(&host)?;
        crate::change::share_left(&host)?;
        assert!(!reloaded(&host));
        assert!(host.exists(LEFT)?);
    }
    crate::change::share_left(&host)?;
    assert!(reloaded(&host));
    assert!(!host.exists(LEFT)?);
    host.calls.take();
    crate::unregister(&host, &host.records()?, 2, false)?;
    assert!(!reloaded(&host));
    assert_eq!(host.config(LEFT)?.as_deref(), Some(r#"{"1":0}"#));
    Ok(())
}

#[test]
fn changes_in_a_row_use_up_no_try() -> Result<()> {
    let host = two_sites()?;
    active(&host, FIRST, 1);
    add(&host, 3)?;
    for _ in 0..5 {
        crate::change::share_memory(&host, None)?;
    }
    assert!(!reloaded(&host));
    for attempt in 1..=3 {
        crate::change::share_memory(&host, None)?;
        crate::change::share_left(&host)?;
        assert_eq!(reloaded(&host), attempt == 3, "try {attempt}");
    }
    Ok(())
}

#[test]
fn a_missing_or_unreadable_status_does_not_delay_the_reload() -> Result<()> {
    for answer in [None, Some("{")] {
        let host = two_sites()?;
        if let Some(text) = answer {
            host.files.borrow_mut().insert(FIRST.into(), text.into());
        }
        add(&host, 3)?;
        let calls = host.calls.borrow();
        let at = calls.iter().position(|call| call.ends_with(RELOAD)).unwrap();
        assert!(calls[..at].contains(&FIRST.to_owned()));
        assert!(!host.exists(LEFT)?);
    }
    Ok(())
}

#[test]
fn an_old_or_damaged_note_starts_with_no_tries() -> Result<()> {
    for note in ["", "{", "\u{FFFD}", r#"{"1":255}"#] {
        let host = two_sites()?;
        let lock = crate::host::own_lock(&host, 1)?;
        add(&host, 3)?;
        drop(lock);
        host.save(LEFT, note.as_bytes())?;
        active(&host, FIRST, 1);
        for attempt in 1..=3 {
            crate::change::share_left(&host)?;
            assert_eq!(reloaded(&host), attempt == 3, "try {attempt}");
        }
        assert!(!host.exists(LEFT)?);
    }
    Ok(())
}

#[test]
fn removing_a_site_waits_for_a_request_on_another_site() -> Result<()> {
    let host = two_sites()?;
    add(&host, 3)?;
    host.calls.take();
    active(&host, FIRST, 1);
    crate::unregister(&host, &host.records()?, 3, false)?;
    assert!(!reloaded(&host));
    assert!(host.exists(LEFT)?);
    active(&host, FIRST, 0);
    crate::change::share_left(&host)?;
    assert!(reloaded(&host));
    assert!(host.config(POOL)?.unwrap().contains("pm = static"));
    assert!(!host.exists(LEFT)?);
    Ok(())
}

fn older_pool(host: &Machine, id: u64) -> Result<String> {
    let mut record = registry::one(host, id)?.unwrap();
    let path = format!("/etc/systemd/system/app-{id}-web.conf");
    let current = host.config(&path)?.unwrap();
    let old = format!("; older agent\n{current}");
    host.install(&path, Some(&old))?;
    record.installed.insert(path.clone(), old);
    record.save(host)?;
    host.load(|file| file == path);
    Ok(current)
}

fn configure(host: &Machine) -> Result<()> {
    configure_server(host, ProvisionRole::App, Ok((host.records()?, None)));
    assert!(tuning_errors(host).is_empty(), "{:?}", tuning_errors(host));
    Ok(())
}

#[test]
fn configure_keeps_the_busy_pool_even_through_a_deploy_and_updates_the_idle_site() -> Result<()> {
    let host = two_sites()?;
    host.install(CADDY, Some(OLD_CADDY))?;
    let current = older_pool(&host, 1)?;
    let second = older_pool(&host, 2)?;
    let old = host.config(POOL)?.unwrap();
    let unit = "/etc/systemd/system/app-1-web.service";
    let new_unit = host.config(unit)?;
    host.install(unit, None)?;
    active(&host, FIRST, 1);
    active(&host, SECOND, 0);
    host.calls.take();
    host.status_time.set(Duration::ZERO);

    configure(&host)?;
    assert!(!reloaded(&host));
    assert!(host.exists(LEFT)?);
    assert!(!host.calls.borrow().contains(&format!("write {POOL}")));
    assert_eq!(host.config(POOL)?.as_ref(), Some(&old));
    assert_eq!(host.config(unit)?, new_unit);
    assert!(host.calls.borrow().contains(&SECOND.to_owned()));
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|call| call.ends_with("try-reload-or-restart app-2-web.service"))
    );
    assert_eq!(host.config("/etc/systemd/system/app-2-web.conf")?, Some(second));
    assert!(host.status_time.get() <= crate::usage::STATUS);

    let records = host.records()?;
    let (record, site, ..) = crate::registered(&host, &records, 1)?;
    assert_eq!(record.installed[POOL], old);
    assert!(record.coming.is_empty());
    crate::change::reload(&host, &site)?;
    assert_eq!(host.loaded.borrow()[POOL], old);
    host.calls.take();

    active(&host, FIRST, 0);
    crate::change::share_left(&host)?;
    assert!(reloaded(&host));
    assert_eq!(host.loaded.borrow()[POOL], current);
    assert_eq!(registry::one(&host, 1)?.unwrap().installed[POOL], current);
    assert!(!host.exists(LEFT)?);
    Ok(())
}

#[test]
fn php_has_time_to_answer_on_a_server_with_many_sites() -> Result<()> {
    let host = two_sites()?;
    let record = registry::one(&host, 1)?.unwrap();
    let limit = |sites| {
        host.status_time.take();
        has_requests(&host, &record, sites);
        host.status_time.get()
    };
    assert!(limit(400) >= Duration::from_millis(25));
    // `configure` has 120 seconds for everything, also when no site answers.
    assert!(limit(400) * 400 <= Duration::from_secs(10));
    assert!(limit(20) * 20 <= crate::usage::STATUS);
    Ok(())
}

#[test]
fn configure_does_not_spend_or_reset_a_try() -> Result<()> {
    let host = two_sites()?;
    host.install(CADDY, Some(OLD_CADDY))?;
    let current = older_pool(&host, 1)?;
    active(&host, FIRST, 2);
    for attempt in 1..=3 {
        configure(&host)?;
        assert!(!reloaded(&host));
        crate::change::share_left(&host)?;
        assert_eq!(reloaded(&host), attempt == 3, "try {attempt}");
    }
    assert_eq!(host.loaded.borrow()[POOL], current);
    assert!(!host.exists(LEFT)?);
    Ok(())
}

#[test]
fn configure_reports_a_note_it_cannot_save_and_keeps_the_old_pool() -> Result<()> {
    let host = two_sites()?;
    host.install(CADDY, Some(OLD_CADDY))?;
    older_pool(&host, 1)?;
    let old = host.config(POOL)?;
    active(&host, FIRST, 1);
    host.reject.set(LEFT);
    configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
    assert!(tuning_errors(&host).iter().any(|error| error.contains("site 1")));
    assert!(!reloaded(&host));
    assert_eq!(host.config(POOL)?, old);
    host.reject.set("");
    configure(&host)?;
    assert!(host.exists(LEFT)?);
    Ok(())
}

#[test]
fn configure_asks_before_an_upgrade_but_repairs_a_busy_site_at_once() -> Result<()> {
    let host = two_sites()?;
    host.install(CADDY, Some(OLD_CADDY))?;
    let current = older_pool(&host, 1)?;
    configure(&host)?;
    assert!(host.calls.take().contains(&FIRST.to_owned()), "no status answer");
    assert_eq!(host.loaded.borrow()[POOL], current);

    active(&host, FIRST, 1);
    host.install(POOL, None)?;
    configure(&host)?;
    assert!(reloaded(&host));
    assert_eq!(host.loaded.borrow()[POOL], current);

    older_pool(&host, 1)?;
    host.save(&registry::unloaded(1), b"")?;
    host.calls.take();
    configure(&host)?;
    assert!(reloaded(&host));
    assert!(!host.exists(&registry::unloaded(1))?);

    older_pool(&host, 1)?;
    let mut record = registry::one(&host, 1)?.unwrap();
    record.coming.insert(POOL.into(), current.clone());
    record.save(&host)?;
    host.calls.take();
    configure(&host)?;
    assert!(reloaded(&host));
    assert_eq!(host.loaded.borrow()[POOL], current);
    assert!(!host.exists(LEFT)?);
    Ok(())
}

fn protect(host: &Machine) -> Result<()> {
    use sokmo_engine::protection::{Mode, Protection, Uploads};
    let protection = Protection {
        mode: Mode::On,
        uploads: Some(Uploads {
            arrive: true,
            ..Uploads::default()
        }),
        ..Protection::default()
    };
    crate::protection::apply(host, 1, &protection, &host.records()?, None)
}

#[test]
fn adding_the_upload_check_back_waits_but_removing_a_broken_check_cannot() -> Result<()> {
    let host = two_sites()?;
    active(&host, FIRST, 1);
    protect(&host)?;
    assert!(host.names_check());
    host.gone.set(true);
    host.unreadable.set(true);
    host.stuck.set(CHECK);
    crate::protection::count(&host)?;
    assert!(!host.names_check());
    let without = host.config(POOL)?;

    host.stuck.set("");
    host.calls.take();
    crate::protection::count(&host)?;
    assert!(!reloaded(&host));
    assert!(host.exists(LEFT)?);
    assert_eq!(host.config(POOL)?, without);
    assert!(
        host.exists(&registry::unloaded(1))?,
        "only a reload clears the repair marker"
    );
    let writes = host.calls.take();
    let at = |path: &str| writes.iter().position(|call| *call == format!("write {path}")).unwrap();
    assert!(at(&registry::unloaded(1)) < at(CHECK));
    for attempt in 1..=3 {
        host.calls.take();
        crate::change::share_left(&host)?;
        crate::protection::count(&host)?;
        assert_eq!(host.names_check(), attempt == 3, "try {attempt}");
        let asked = host.calls.borrow().iter().filter(|call| *call == FIRST).count();
        assert_eq!(asked, usize::from(attempt < 3));
    }
    assert!(!host.exists(LEFT)?);
    assert!(!host.exists(&registry::unloaded(1))?);
    Ok(())
}

#[test]
fn configure_only_waits_with_the_same_upload_check() -> Result<()> {
    let host = two_sites()?;
    host.install(CADDY, Some(OLD_CADDY))?;
    active(&host, FIRST, 1);
    protect(&host)?;
    assert!(host.names_check());

    let current = older_pool(&host, 1)?;
    let mut record = registry::one(&host, 1)?.unwrap();
    let old_check = format!("{}\n", record.installed[CHECK]);
    host.install(CHECK, Some(&old_check))?;
    record.installed.insert(CHECK.into(), old_check);
    record.save(&host)?;
    host.calls.take();
    configure(&host)?;
    assert!(reloaded(&host));
    assert_eq!(host.loaded.borrow()[POOL], current);
    assert!(!host.exists(LEFT)?);

    older_pool(&host, 1)?;
    host.calls.take();
    configure(&host)?;
    assert!(!reloaded(&host));
    assert!(host.exists(LEFT)?);
    crate::protection::apply(&host, 1, &Default::default(), &host.records()?, None)?;
    assert!(!host.names_check());
    assert!(reloaded(&host));
    Ok(())
}

#[test]
fn a_failed_reload_can_leave_php_using_the_broken_check() -> Result<()> {
    let host = two_sites()?;
    protect(&host)?;
    host.gone.set(true);
    host.unreadable.set(true);
    host.stuck.set(CHECK);
    host.reject.set("try-reload-or-restart");
    crate::protection::count(&host)?;
    assert!(host.names_check());
    assert!(!host.config(POOL)?.unwrap().contains(CHECK));
    assert!(host.exists(&registry::unloaded(1))?);

    host.reject.set("");
    host.stuck.set("");
    // A wait for a new share of memory must not hide this failed reload.
    host.save(LEFT, br#"{"1":1}"#)?;
    active(&host, FIRST, 1);
    host.calls.take();
    crate::protection::count(&host)?;
    assert!(reloaded(&host));
    assert!(host.names_check() && !host.no_answer());
    assert!(!host.exists(&registry::unloaded(1))?);
    Ok(())
}

#[test]
fn panel_memory_changes_how_many_php_pools_stay_ready() -> Result<()> {
    let host = two_sites()?;
    host.install("/etc/systemd/system/sokmo-web.service", Some("[Service]"))?;
    crate::change::share_memory(&host, None)?;
    assert!(host.config(POOL)?.unwrap().contains("pm = ondemand"));
    Ok(())
}
