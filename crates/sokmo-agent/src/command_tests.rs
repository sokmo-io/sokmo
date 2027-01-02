use super::*;

const SHARED_LOCKS: [&str; 2] = ["sokmo-agent.lock", "sokmo-configure.lock"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Locks {
    None,
    Both,
    SiteThenBoth,
}

#[test]
fn site_and_unit_commands() -> Result<()> {
    use self::Locks::{Both, None as NoLocks, SiteThenBoth};
    use Preparation::{None as NoPrep, Php, Settle};
    let apply = serde_json::to_vec(&tests::spec(7))?;
    // Command, locks in order, input limit (None skips stdin), preparation before registration checks.
    for (line, expected, limit, preparation) in [
        ("site diagnose 7", NoLocks, Some(LIMIT), NoPrep),
        ("site diagnose 7 --since 1", NoLocks, Some(LIMIT), NoPrep),
        ("site diagnose 7 --since 1 --trial", NoLocks, Some(LIMIT), NoPrep),
        ("site look 7 /up 1", NoLocks, Some(LIMIT), NoPrep),
        ("site answer 7 /up", NoLocks, Some(LIMIT), NoPrep),
        ("site removal 7", Both, Some(LIMIT), NoPrep),
        ("site owner 7", Both, Some(LIMIT), NoPrep),
        ("site keys 7", Both, Some(LIMIT), NoPrep),
        ("site pg-ca 7", Both, Some(LIMIT), NoPrep),
        ("site database-ca 7", Both, Some(LIMIT), NoPrep),
        ("site apply", SiteThenBoth, Some(LIMIT), NoPrep),
        ("site prepare 7", SiteThenBoth, Some(LIMIT), NoPrep),
        ("site sleep 7", SiteThenBoth, Some(LIMIT), NoPrep),
        ("site wake 7", SiteThenBoth, Some(LIMIT), NoPrep),
        ("site remove 7", SiteThenBoth, Some(REMOVAL_LIMIT), NoPrep),
        (
            "site remove 7 --drop-database",
            SiteThenBoth,
            Some(REMOVAL_LIMIT),
            NoPrep,
        ),
        ("site release 7 current migrate", SiteThenBoth, Some(LIMIT), Php),
        ("site command 7 1111111aaaaaaa", SiteThenBoth, Some(LIMIT), Php),
        ("site try 7 1111111aaaaaaa /up", SiteThenBoth, Some(LIMIT), Php),
        ("unit 7 start web", SiteThenBoth, Some(LIMIT), Php),
        ("unit 7 start workers", SiteThenBoth, Some(LIMIT), Settle),
        ("unit 7 start all", SiteThenBoth, Some(LIMIT), Php),
        ("unit 7 stop web", SiteThenBoth, Some(LIMIT), Settle),
        ("unit 7 stop workers", SiteThenBoth, Some(LIMIT), Settle),
        ("unit 7 stop all", SiteThenBoth, Some(LIMIT), Settle),
        ("unit 7 restart web", SiteThenBoth, Some(LIMIT), Php),
        ("unit 7 restart workers", SiteThenBoth, Some(LIMIT), Settle),
        ("unit 7 restart all", SiteThenBoth, Some(LIMIT), Php),
        ("unit 7 restart environment", SiteThenBoth, Some(LIMIT), Php),
        ("unit 7 reload web", SiteThenBoth, Some(LIMIT), Php),
        ("unit 7 refresh web", SiteThenBoth, Some(LIMIT), Php),
        ("unit 7 is-active web", Both, Some(LIMIT), NoPrep),
        ("unit 7 is-active workers", Both, Some(LIMIT), NoPrep),
        ("unit 7 is-active all", Both, Some(LIMIT), NoPrep),
        ("journal 7 web 10", Both, Some(LIMIT), NoPrep),
        ("journal 7 worker 10 json", Both, Some(LIMIT), NoPrep),
        ("journal 7 scheduler 10 json cursor", Both, Some(LIMIT), NoPrep),
        ("journal 7 web 10 follow", Both, None, NoPrep),
        ("journal 7 web 10 follow cursor", Both, None, NoPrep),
    ] {
        let args: Vec<_> = line.split_whitespace().collect();
        let command = site_command(&args).expect(line);
        assert_eq!(command.limit(), limit, "{line}");
        assert_eq!(command.preparation(), preparation, "{line}");
        let dir = tempfile::tempdir()?;
        let host = TestHost(dir.path());
        let data = if line == "site apply" { &apply[..] } else { &[] };
        let held = command.locks(&host, data)?;
        assert_eq!(held.is_some(), expected != NoLocks, "{line}");
        for name in SHARED_LOCKS {
            assert_eq!(
                host::try_lock(dir.path().join(name))?.is_none(),
                expected != NoLocks,
                "{line}: {name}"
            );
        }
        assert_eq!(
            host::try_own_lock(&host, 7)?.is_none(),
            expected == SiteThenBoth,
            "{line}"
        );
    }
    Ok(())
}

#[test]
fn a_failed_site_lock_leaves_both_shared_locks_untouched() -> Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::create_dir(dir.path().join("sokmo-site-7.lock"))?;
    let command = site_command(&["unit", "7", "restart", "web"]).unwrap();

    assert!(command.locks(&TestHost(dir.path()), &[]).is_err());
    for name in SHARED_LOCKS {
        assert!(!dir.path().join(name).try_exists()?, "{name}");
    }
    Ok(())
}

#[test]
fn a_failed_agent_lock_leaves_the_configure_lock_untouched() -> Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::create_dir(dir.path().join("sokmo-agent.lock"))?;
    let command = site_command(&["unit", "7", "restart", "web"]).unwrap();

    assert!(command.locks(&TestHost(dir.path()), &[]).is_err());
    assert!(dir.path().join("sokmo-site-7.lock").is_file());
    assert!(!dir.path().join("sokmo-configure.lock").try_exists()?);
    Ok(())
}

struct TestHost<'a>(&'a std::path::Path);

impl Host for TestHost<'_> {
    fn lock_dir(&self) -> std::path::PathBuf {
        self.0.into()
    }

    fn run(&self, _: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        panic!("No command should run")
    }
}

#[test]
fn invalid_commands_keep_their_input_and_lock_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let host = TestHost(dir.path());
    let command = site_command(&["site", "remove", "bad", "--other"]).unwrap();
    assert_eq!(command.limit(), Some(REMOVAL_LIMIT));
    let error = command.locks(&host, &[]).err().unwrap();
    assert_eq!(error.to_string(), "invalid digit found in string");
    assert_eq!(dir.path().read_dir()?.count(), 0);
    let command = site_command(&["site", "remove", "7", "--other"]).unwrap();
    {
        let _held = command.locks(&host, &[])?;
        assert!(host::try_own_lock(&host, 7)?.is_none());
        for name in SHARED_LOCKS {
            assert!(host::try_lock(dir.path().join(name))?.is_none(), "{name}");
        }
    }
    let command = site_command(&["journal", "7", "web", "1", "follow", "x", "y"]).unwrap();
    assert_eq!(command.limit(), None);
    let command = site_command(&["unit", "7", "unknown", "web"]).unwrap();
    assert_eq!(command.preparation(), Preparation::Settle);
    let _held = command.locks(&host, &[])?;
    assert!(host::try_own_lock(&host, 7)?.is_none());
    Ok(())
}

#[test]
fn sleep_and_wake_accept_only_the_site_number_after_the_verb() -> Result<()> {
    for verb in ["wake", "sleep", "prepare"] {
        let args = ["--owner", "owner-7", "site", verb, "7"];
        let (owner, command) = owner_in(&args)?;
        assert_eq!(owner, Some("owner-7"));
        assert!(site_command(command).is_some());
        assert!(site_command(&["site", verb, "7", "extra"]).is_none());
        assert!(site_command(&["site", verb]).is_none());
    }
    Ok(())
}
