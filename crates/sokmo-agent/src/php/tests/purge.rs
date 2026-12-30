use super::*;

#[test]
fn a_purge_keeps_only_the_last_terminal_choice() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let at = |path: &str| root.path().join(path.trim_start_matches('/'));
    let choice = at(CHOICE_PATH);
    let kept = at(KEPT_CHOICE);
    fs::create_dir_all(at("etc")).unwrap();
    fs::create_dir_all(at("var/lib")).unwrap();
    let mut script = include_str!("../../../debian/postrm").to_owned();
    for part in ["/etc/", "/run/", "/usr/lib/", "/var/lib/"] {
        script = script.replace(part, &format!("{}{part}", root.path().display()));
    }
    let script = format!("nft() {{ :; }}\nsystemctl() {{ return 1; }}\n{script}");
    let run = |action| {
        let ran = std::process::Command::new("sh")
            .args(["-c", &script, "postrm", action])
            .output()
            .unwrap();
        assert!(ran.status.success(), "{ran:?}");
    };
    run("purge");
    fs::write(&choice, "8.4\n").unwrap();
    for action in ["upgrade", "remove"] {
        run(action);
        assert!(!kept.exists());
        assert_eq!(fs::read_to_string(&choice).unwrap(), "8.4\n");
    }
    run("purge");
    run("purge");
    assert!(!choice.exists());
    assert_eq!(fs::read_to_string(&kept).unwrap(), "8.4\n");
    fs::write(&choice, "8.5\n").unwrap();
    run("purge");
    assert_eq!(fs::read_to_string(&kept).unwrap(), "8.5\n");

    fs::remove_file(&kept).unwrap();
    symlink(at("etc"), &kept).unwrap();
    fs::write(&choice, "8.4\n").unwrap();
    run("purge");
    assert!(!choice.exists() && !kept.is_symlink());
    assert_eq!(fs::read_to_string(&kept).unwrap(), "8.4\n");
    symlink(&kept, &choice).unwrap();
    run("purge");
    assert!(!choice.is_symlink() && !kept.is_symlink());
    fs::create_dir_all(&kept).unwrap();
    fs::write(&choice, "8.4\n").unwrap();
    run("purge");
    assert!(!choice.exists() && fs::read_dir(&kept).unwrap().next().is_none());

    fs::rename(at("var/lib/sokmo"), at("other")).unwrap();
    symlink(at("etc"), at("var/lib/sokmo")).unwrap();
    fs::write(&choice, "8.4\n").unwrap();
    run("purge");
    assert!(!choice.exists() && !kept.exists());
    fs::create_dir(&choice).unwrap();
    run("purge");
}

fn after_purge(kept: &str) -> Fixture {
    let fixture = Fixture::new();
    let server = &fixture.server;
    server.install(SOURCE_PATH, Some("old")).unwrap();
    server.install(KEPT_CHOICE, Some(kept)).unwrap();
    for path in ["/usr/bin/php8.4", "/usr/bin/php8.5"] {
        server.programs.borrow_mut().insert(path.into());
        server.install(path, Some("")).unwrap();
    }
    fixture
}

#[test]
fn the_next_configure_can_finish_restoring_the_choice() {
    let fixture = after_purge("8.4\n");
    let server = &fixture.server;
    server.broken.set(CHOICE_PATH);
    assert!(configure(server).is_err());
    server.broken.set("");
    configure(server).unwrap();
    assert_eq!(server.choice().as_deref(), Some("8.4\n"));
    assert!(!server.exists(KEPT_CHOICE).unwrap());
}

#[test]
fn a_folder_that_is_not_safe_gives_no_choice() {
    let fixture = after_purge("8.4\n");
    fixture.server.broken.set("/var/lib/sokmo");
    configure(&fixture.server).unwrap();
    assert_eq!(fixture.server.choice().as_deref(), Some("8.5\n"));
}

#[test]
fn a_kept_choice_that_cannot_be_deleted_overrules_nothing() {
    let fixture = after_purge("8.4\n");
    let server = &fixture.server;
    server.broken.set(KEPT_CHOICE);
    configure(server).unwrap();
    assert_eq!(server.choice().as_deref(), Some("8.4\n"));
    server.install(CHOICE_PATH, Some("8.5\n")).unwrap();
    configure(server).unwrap();
    assert_eq!(server.choice().as_deref(), Some("8.5\n"));
}

#[test]
fn a_reinstall_uses_the_choice_from_a_purge_once() {
    let fixture = after_purge("8.4\n");
    let server = &fixture.server;
    assert_eq!(server.answers().as_deref(), Some("/usr/bin/php8.5"));
    configure(server).unwrap();
    assert_eq!(server.answers().as_deref(), Some(TERMINAL_PATH));
    assert_eq!(server.choice().as_deref(), Some("8.4\n"));
    server.install(CHOICE_PATH, None).unwrap();
    configure(server).unwrap();
    assert_eq!(server.choice().as_deref(), Some("8.5\n"));
}

#[test]
fn a_purge_never_overrules_a_newer_choice_or_someones_own_php() {
    for manual in [None, Some("/opt/php/bin/php")] {
        let fixture = after_purge("8.4\n");
        let server = &fixture.server;
        server.by_hand.set(manual);
        if manual.is_none() {
            server.install(CHOICE_PATH, Some("8.5\n")).unwrap();
        }
        configure(server).unwrap();
        assert_eq!(server.answers().as_deref(), manual.or(Some(TERMINAL_PATH)));
        assert_eq!(server.choice().as_deref(), manual.is_none().then_some("8.5\n"));
        assert!(!server.exists(KEPT_CHOICE).unwrap());
    }
}

#[test]
fn a_reinstall_discards_an_unusable_choice_from_a_purge() {
    for bad in [
        "",
        "8.7",
        "../8.4",
        "8.4\n8.5",
        "8.4\0",
        "unreadable",
        &format!("8.4\n{}", " ".repeat(100_000)),
    ] {
        let fixture = after_purge(bad);
        configure(&fixture.server).unwrap();
        assert_eq!(fixture.server.choice().as_deref(), Some("8.5\n"));
        assert!(!fixture.server.exists(KEPT_CHOICE).unwrap());
    }
    let fixture = after_purge("8.4\n");
    fixture.server.install("/usr/bin/php8.4", None).unwrap();
    configure(&fixture.server).unwrap();
    assert_eq!(fixture.server.choice().as_deref(), Some("8.5\n"));
}

#[test]
fn prerm_only_ends_extensions_on_removal_and_never_blocks_it() -> Result<()> {
    let root = tempfile::tempdir()?;
    let agent = root.path().join("sokmo-agent");
    let calls = root.path().join("calls");
    sokmo_engine::runner::write_program(
        &agent,
        r#"#!/bin/sh
echo "$*" >> calls
if read -r line; then exit 2; fi
if [ "$status" = slow ]; then exec sleep 20; fi
if [ "$status" = 1 ]; then printf 'Failed to restart\nError: site 2 is busy.\n' >&2; fi
exit "$status"
"#,
    )?;
    let script = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/debian/prerm"))
        .context("Missing debian/prerm")?
        .replace("timeout -k 2 60 ", "timeout -k 2 1 ")
        .replace("/usr/sbin/sokmo-agent", agent.to_str().unwrap());
    // What dpkg reads is not for the agent.
    let input = root.path().join("input");
    fs::write(&input, "yes\n")?;
    let run = |args: &str, status: &str| {
        let ran = std::process::Command::new("sh")
            .current_dir(root.path())
            .stdin(fs::File::open(&input).unwrap())
            .args(["-c", &script, "prerm"])
            .args(args.split_whitespace())
            .env("status", status)
            .output()
            .unwrap();
        assert!(ran.status.success(), "{ran:?}");
        String::from_utf8(ran.stderr).unwrap()
    };
    for args in [
        "upgrade 2",
        "failed-upgrade 1",
        "deconfigure in-favour other 2",
        "remove in-favour other 2",
        "remove extra",
        "",
    ] {
        assert!(run(args, "1").is_empty(), "{args}");
    }
    assert!(!calls.exists());
    assert!(run("remove", "0").is_empty());
    assert_eq!(fs::read_to_string(&calls)?, "php extensions end\n");
    let warning = |why: &str| {
        format!(
            "Xdebug or PCOV can still be on. {why} To end them, install sokmo-agent again, wait a minute and remove it again.\n"
        )
    };
    assert_eq!(run("remove", "1"), warning("site 2 is busy."));
    for status in ["slow", "137"] {
        assert_eq!(run("remove", status), warning("The agent took too long."));
    }
    assert_eq!(run("remove", "101"), warning("The agent failed."));
    fs::remove_file(agent)?;
    assert_eq!(run("remove", "0"), warning("The agent failed."));
    Ok(())
}

#[test]
fn a_removal_turns_the_timers_off_and_only_a_purge_takes_them_away() -> Result<()> {
    const TIMERS: [&str; 5] = ["updates", "changes", "openings", "php-usage", "php-extensions"];
    let root = tempfile::tempdir()?;
    let units = root.path().join("etc/systemd/system");
    fs::create_dir_all(&units)?;
    let mut script = include_str!("../../../debian/postrm").to_owned();
    for part in ["/etc/", "/run/", "/usr/lib/", "/var/lib/"] {
        script = script.replace(part, &format!("{}{part}", root.path().display()));
    }
    let script = format!("nft() {{ :; }}\nsystemctl() {{ echo \"$*\" >> calls; return $status; }}\n{script}");
    let run = |action: &str, status: &str| {
        let ran = std::process::Command::new("sh")
            .current_dir(root.path())
            .env("status", status)
            .args(["-c", &script, "postrm", action])
            .output()
            .unwrap();
        assert!(ran.status.success(), "{ran:?}");
        let calls = fs::read_to_string(root.path().join("calls")).unwrap_or_default();
        let _ = fs::remove_file(root.path().join("calls"));
        (calls, String::from_utf8(ran.stderr).unwrap())
    };
    let nothing = (String::new(), String::new());
    assert_eq!(run("remove", "1"), nothing);
    let files = || TIMERS.map(|name| ["timer", "service"].map(|kind| units.join(format!("sokmo-{name}.{kind}"))));
    for file in files().iter().flatten() {
        fs::write(file, "")?;
    }
    assert_eq!(run("upgrade", "1"), nothing);
    let off = TIMERS
        .map(|name| format!("disable --now sokmo-{name}.timer\n"))
        .concat();
    assert_eq!(run("remove", "0"), (off.clone(), String::new()));
    let (calls, says) = run("remove", "1");
    assert_eq!(calls, off);
    assert_eq!(says.lines().count(), TIMERS.len());
    assert!(says.contains("Run on the server: systemctl disable --now sokmo-openings.timer\n"));
    assert!(files().iter().flatten().all(|file| file.exists()));
    let (calls, says) = run("purge", "0");
    assert!(calls.starts_with(&off) && calls.contains("daemon-reload"), "{calls}");
    assert!(says.is_empty(), "{says}");
    assert!(!files().iter().flatten().any(|file| file.exists()));
    Ok(())
}
