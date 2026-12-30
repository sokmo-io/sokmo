use super::*;
use sokmo_engine::job::JobOutput;

const QUERY: &str = "/usr/bin/dpkg-query -W -f ${binary:Package}\t${db:Status-Want}\t${db:Status-Eflag}\n";
const APT: &str = "/usr/bin/apt-get -q -o DPkg::Lock::Timeout=10 -o Dpkg::Options::=--force-confdef \
                   -o Dpkg::Options::=--force-confold install -y";

#[test]
fn a_package_cut_off_while_unpacking_is_installed_again_before_the_new_ones() {
    let fixture = Fixture::new();
    fixture
        .server
        .flags
        .set("base-files\tinstall\tok\nlibc6:amd64\tinstall\treinstreq\n");
    fixture.server.broken.set("--fix-broken");
    fixture.php().install(NOW).unwrap();
    let calls = fixture.calls();
    let at = |text: &str| calls.iter().position(|call| call.contains(text)).expect(text);
    assert!(at("--fix-broken") < at(QUERY));
    assert!(at(QUERY) < at("--reinstall"));
    assert!(at("--reinstall") < at("--download-only"));
    assert_eq!(
        calls[at("--reinstall")],
        format!("{APT} --reinstall --no-remove --no-install-recommends libc6:amd64")
    );
}

/// The calls of an update whose first upgrade gives `first`.
fn updated(first: Result<(), &'static str>) -> (Result<()>, Vec<String>) {
    let fixture = Fixture::new();
    fixture.server.flags.set("libc6:amd64\tinstall\treinstreq\n");
    let mut upgrades = Cell::new(0);
    let result = crate::system::update_packages(&fixture.server, |step, args| {
        let call = format!("{step} {}", args.join(" "));
        fixture.server.calls.borrow_mut().push(call);
        if step == "install" {
            upgrades.set(upgrades.get() + 1);
        }
        match first {
            Err(error) if step == "install" && upgrades.get() == 1 => bail!("{error}"),
            _ => Ok(()),
        }
    });
    assert!(*upgrades.get_mut() > 0);
    (result, fixture.calls())
}

const UPGRADE: &str = "install -y --only-upgrade sokmo-agent";

/// Installing a database again can restart it, and nobody asked for this update.
#[test]
fn an_update_that_works_leaves_the_other_packages_alone() {
    let (result, calls) = updated(Ok(()));
    result.unwrap();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls[1], UPGRADE);
}

#[test]
fn an_update_that_fails_repairs_the_packages_and_tries_once_more() {
    let (result, calls) = updated(Err("E: dpkg was interrupted"));
    result.unwrap();
    assert_eq!(calls[1], UPGRADE);
    assert!(calls[2..].iter().any(|call| call.contains("--reinstall")));
    assert_eq!(calls.last().unwrap(), UPGRADE);
}

#[test]
fn an_update_beside_another_program_of_apt_repairs_nothing() {
    let error = "E: Could not get lock /var/lib/dpkg/lock-frontend";
    let (result, calls) = updated(Err(error));
    assert_eq!(result.unwrap_err().to_string(), error);
    assert_eq!(calls.last().unwrap(), UPGRADE);
    assert_eq!(calls.len(), 2);
}

#[test]
fn with_nothing_marked_the_query_is_the_last_command() {
    let fixture = Fixture::new();
    fixture
        .server
        .flags
        .set("reinstreq\tinstall\tok\nlibc6:amd64\tinstall\tok\n");
    fixture.php().repair().unwrap();
    assert_eq!(
        fixture.calls(),
        [
            "/usr/bin/dpkg --force-confdef --force-confold --configure -a".to_owned(),
            format!("{APT} --fix-broken --no-remove"),
            QUERY.to_owned(),
        ]
    );
}

#[test]
fn two_marked_packages_go_in_one_call() {
    let fixture = Fixture::new();
    fixture
        .server
        .flags
        .set("libc6:amd64\tinstall\treinstreq\nbase-files\tinstall\tok\nphp8.4-cli\tinstall\treinstreq\n");
    fixture.php().repair().unwrap();
    let calls = fixture.calls();
    let installs: Vec<_> = calls.iter().filter(|call| call.contains("--reinstall")).collect();
    assert_eq!(installs.len(), 1);
    assert!(installs[0].ends_with(" libc6:amd64 php8.4-cli"));
}

#[test]
fn a_package_that_cannot_be_repaired_is_named_and_the_next_command_decides() {
    for failure in ["--reinstall", "unavailable"] {
        let fixture = Fixture::new();
        fixture.server.flags.set("shop-tools\tinstall\treinstreq\n");
        fixture.server.broken.set(failure);
        let output = RefCell::new(JobOutput::default());
        let hear = |line: Option<&str>| {
            if let Some(line) = line {
                output.borrow_mut().push(line);
            }
        };
        fixture.php().heard_by(&hear).install(NOW).unwrap();
        let lines = output.into_inner().lines;
        assert!(
            lines[0].starts_with("shop-tools is not fully installed") && lines[0].ends_with("on the server."),
            "{lines:?}"
        );
        let calls = fixture.calls();
        assert_eq!(calls.iter().filter(|line| line.contains("--reinstall")).count(), 1);
        // The query after the repair decides what is named.
        assert_eq!(calls.iter().filter(|line| *line == QUERY).count(), 2);
        assert!(calls.iter().any(|line| line.contains("--download-only")));
    }
}

#[test]
fn a_package_on_hold_is_named_and_left_as_it_is() {
    for (flags, installs) in [
        ("shop-tools\thold\treinstreq\n", 0),
        ("shop-tools\thold\treinstreq\nlibc6:amd64\tinstall\treinstreq\n", 1),
    ] {
        let fixture = Fixture::new();
        fixture.server.flags.set(flags);
        fixture.server.broken.set("unavailable");
        let named = RefCell::new(String::new());
        let hear = |line: Option<&str>| named.borrow_mut().push_str(line.unwrap_or_default());
        fixture.php().heard_by(&hear).repair().unwrap();
        assert!(
            named
                .borrow()
                .contains("shop-tools is not fully installed. Sokmo leaves it, because it is on hold.")
        );
        let calls = fixture.calls();
        let again: Vec<_> = calls.iter().filter(|call| call.contains("--reinstall")).collect();
        assert_eq!(again.len(), installs);
        assert!(
            again
                .iter()
                .all(|call| call.ends_with("--no-install-recommends libc6:amd64"))
        );
    }
}

#[test]
fn an_option_or_an_instruction_to_remove_never_reaches_apt() {
    for flags in [
        "--allow-downgrades\tinstall\treinstreq\n",
        "shop-tools-\tinstall\treinstreq\n",
        "shop-tools:amd64-\tinstall\treinstreq\n",
        "shop-tools=1\tinstall\treinstreq\n",
    ] {
        let fixture = Fixture::new();
        fixture.server.flags.set(flags);
        fixture.php().repair().unwrap();
        assert!(!fixture.calls().iter().any(|call| call.contains("--reinstall")));
    }
}

#[test]
fn one_package_that_cannot_be_downloaded_does_not_stop_the_others() {
    let fixture = Fixture::new();
    fixture
        .server
        .flags
        .set("libc6:amd64\tinstall\treinstreq\nshop-tools\tinstall\treinstreq\n");
    fixture.server.broken.set("--reinstall");
    fixture.php().repair().unwrap();
    let calls = fixture.calls();
    let again: Vec<_> = calls
        .iter()
        .filter_map(|call| call.split_once("--no-install-recommends "))
        .map(|(_, names)| names)
        .collect();
    assert_eq!(again, ["libc6:amd64 shop-tools", "libc6:amd64", "shop-tools"]);
}

#[test]
fn a_repaired_package_is_not_named() {
    let fixture = Fixture::new();
    fixture.server.flags.set("libc6:amd64\tinstall\treinstreq\n");
    let named = RefCell::new(String::new());
    let hear = |line: Option<&str>| named.borrow_mut().push_str(line.unwrap_or_default());
    fixture.php().heard_by(&hear).repair().unwrap();
    assert_eq!(*named.borrow(), "");
}
