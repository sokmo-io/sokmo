use super::*;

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
