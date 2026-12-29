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
