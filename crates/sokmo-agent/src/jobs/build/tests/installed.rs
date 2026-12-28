//! The installed packages of one build in the next one.

use std::os::unix::fs::PermissionsExt;

use sokmo_engine::build::Packages;
use sokmo_engine::build::packages::KEPT_INSTALLED;

use super::super::installed::{self, Part, stays_inside};
use super::really::{Refuses, lock};
use super::*;

fn packages(status: &JobStatus) -> (Packages, Packages) {
    let report = status.build.as_ref().unwrap();
    (report.php_packages.unwrap(), report.frontend_packages.unwrap())
}

const BOTH: (Packages, Packages) = (Packages::Kept, Packages::Kept);
const FIRST: (Packages, Packages) = (Packages::NothingKept, Packages::NothingKept);

impl Machine {
    fn good(&self) -> (Packages, Packages) {
        let status = self.deploy();
        assert_eq!(status.problem, None, "{:?}", self.log());
        packages(&status)
    }

    fn said(&self, words: &str) -> usize {
        self.log().iter().filter(|line| line.contains(words)).count()
    }

    /// The files that site 7 keeps, by the start of their name.
    fn installed(&self, start: &str) -> Vec<PathBuf> {
        let names = self.left("installed/7").into_iter();
        let folder = self.dir.path().join("installed/7");
        names
            .filter(|name| name.starts_with(start))
            .map(|name| folder.join(name))
            .collect()
    }
}

#[test]
fn the_next_build_with_the_same_files_unpacks_what_the_last_good_one_installed() {
    let machine = Machine::real();
    assert_eq!(machine.good(), FIRST);
    assert_eq!((machine.said("npm ci"), machine.said("Used the packages kept")), (2, 0));
    assert_eq!(machine.installed("").len(), 4, "{:?}", machine.left("installed/7"));

    assert_eq!(machine.good(), BOTH);
    assert_eq!((machine.said("npm ci"), machine.said("Used the packages kept")), (0, 2));
    // So the one that nobody uses goes first.
    let about = machine.dir.path().join("installed/7/frontend.json");
    let read = || serde_json::from_slice::<serde_json::Value>(&fs::read(&about).unwrap()).unwrap();
    let mut old = read();
    old["used"] = 1.into();
    fs::write(&about, old.to_string()).unwrap();
    assert_eq!(machine.good(), BOTH);
    assert!(read()["used"].as_u64().unwrap() > 1);
    // Composer looks at what it got, and the scripts of packages run again.
    assert_eq!(
        machine.said("--no-plugins --no-autoloader | clean"),
        1,
        "{:?}",
        machine.log()
    );
    assert_eq!(machine.said("npm rebuild -- esbuild"), 1);
    assert_eq!(machine.said("state clean ran"), 1, "{:?}", machine.log());
    let steps = |status: &JobStatus| status.build.as_ref().unwrap().steps.len();
    assert_eq!(steps(&machine.deploy()), 6);
}

/// The build script has all rights of a build. Whatever it does, the next one begins with the clean packages.
#[test]
fn nothing_that_the_app_or_a_package_does_reaches_the_next_build() {
    let machine = Machine::real();
    machine
        .real
        .build
        .set("echo planted >node_modules/esbuild/state; echo planted >vendor/acme/state");
    assert_eq!(machine.good(), FIRST);
    for _ in 0..2 {
        assert_eq!(machine.good(), BOTH);
        assert_eq!(machine.said("state clean ran"), 1, "{:?}", machine.log());
        assert_eq!(machine.said("| clean"), 2, "{:?}", machine.log());
        assert_eq!(machine.said("planted"), 0, "{:?}", machine.log());
    }
}

#[test]
fn only_steps_without_code_of_the_app_or_a_package_write_what_is_kept() {
    let machine = Machine::real();
    for (packages, writers) in [(FIRST, 2), (BOTH, 0)] {
        assert_eq!(machine.good(), packages);
        let units = machine.units();
        let writes = |unit: &&String| unit.contains(&format!(":{}", installed::NEW));
        for unit in units.iter().filter(writes) {
            assert!(
                unit.contains("tar --format=pax -cf - ") && !unit.contains("npm") && !unit.contains("composer install"),
                "{unit}"
            );
            // It cannot change what the build goes on with.
            assert!(
                unit.contains("--property=BindReadOnlyPaths=") && unit.contains(":/var/build/app"),
                "{unit}"
            );
            assert_eq!(unit.matches("--property=BindPaths=").count(), 1, "{unit}");
        }
        assert_eq!(units.iter().filter(writes).count(), writers);
        for unit in &units {
            // Never to write, and never the whole folder.
            assert!(
                !unit.contains(&format!("BindPaths={}/installed", machine.dir.path().display())),
                "{unit}"
            );
            assert_eq!(
                unit.contains("/installed/7/"),
                unit.contains(".tar.zst:/var/build/installed"),
                "{unit}"
            );
        }
        // The scripts of packages have a part in nothing but this build.
        let scripts = units.iter().find(|unit| unit.contains("npm rebuild")).unwrap();
        assert!(!scripts.contains("/frontend/7"), "{scripts}");
        assert!(!scripts.contains(" --property=BindPaths=") || scripts.matches("--property=BindPaths=").count() == 1);
        assert!(scripts.contains("npm_config_cache=/tmp/npm"), "{scripts}");
    }
}

#[test]
fn what_is_kept_belongs_to_root_and_a_build_can_read_it() {
    let machine = Machine::real();
    machine.good();
    let calls = machine.calls.borrow().clone();
    let mut last = 0;
    for part in [Part::Php, Part::Frontend] {
        let given = |call: &String| {
            let file = format!("/work/{ID}/keep-{}/packages.tar.zst", part.folder());
            call.starts_with("/usr/bin/chown --no-dereference root:root -- ") && call.ends_with(&file)
        };
        // Nothing of the build runs any more then.
        last = calls.iter().position(given).unwrap();
        assert!(
            calls[last..].iter().all(|call| !call.starts_with(SYSTEMD_RUN)),
            "{calls:?}"
        );
    }
    assert!(calls[..last].iter().any(|call| call.contains("stop")), "{calls:?}");
    for file in machine.installed("") {
        let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        let is_list = file.extension().is_some_and(|end| end == "json");
        assert_eq!(mode, if is_list { 0o600 } else { 0o644 }, "{}", file.display());
    }
}

#[test]
fn npm_installs_what_is_kept_without_the_app_beside_it() {
    let machine = Machine::real();
    machine.has(".npmrc", "engine-strict=true\n");
    machine.has(".env.example", "planted");
    machine.good();
    let alone = machine
        .log()
        .into_iter()
        .find(|line| line.contains("--ignore-scripts"))
        .unwrap();
    assert_eq!(alone, "npm ci --ignore-scripts | .npmrc package-lock.json package.json");
}

#[test]
fn each_thing_that_decides_about_the_packages_makes_them_new() {
    use Packages::{Changed, Kept, Versions};
    type Edit = fn(&Machine, &mut BuildWork);
    let cases: [(&str, Edit, (Packages, Packages)); 10] = [
        ("nothing", |_, _| {}, BOTH),
        ("other code", |machine, _| machine.has("artisan", "new"), BOTH),
        (
            "the lock file of npm",
            |machine, _| machine.has("package-lock.json", &lock("1.0.1")),
            (Kept, Changed),
        ),
        (
            "package.json",
            |machine, _| machine.has("package.json", r#"{"overrides":{}}"#),
            (Kept, Changed),
        ),
        ("a new .npmrc", |machine, _| machine.has(".npmrc", ""), (Kept, Changed)),
        (
            "the lock file of Composer",
            |machine, _| machine.has("composer.lock", r#"{"packages":[ ]}"#),
            (Changed, Kept),
        ),
        (
            "auth.json",
            |machine, _| machine.has("auth.json", "{}"),
            (Changed, Kept),
        ),
        (
            "the sign-in",
            |_, work| work.sign_in = Some(SIGN_IN.into()),
            (Versions, Kept),
        ),
        (
            "Node.js",
            |_, work| work.frontend.as_mut().unwrap().node = "22".into(),
            (Kept, Versions),
        ),
        (
            "npm",
            |_, work| work.frontend.as_mut().unwrap().manager_version = Some("11.6.0".into()),
            (Kept, Versions),
        ),
    ];
    for (what, edit, expected) in cases {
        let machine = Machine::real();
        machine.good();
        let mut changed = None;
        let status = machine.deploy_with(|work| {
            edit(&machine, work);
            changed = Some(());
        });
        assert_eq!(status.problem, None, "{what}: {:?}", machine.log());
        assert_eq!(packages(&status), expected, "{what}");
        // Somebody who reads only the log finds the reason too.
        for word in [expected.0, expected.1] {
            assert!(
                machine.said(word.message()) > 0,
                "{what}: {word:?} in {:?}",
                machine.log()
            );
        }
        // One file for each part, and never the one from before beside it.
        assert_eq!(machine.installed("").len(), 4, "{what}");
        let kept: String = machine
            .installed("php.json")
            .iter()
            .map(|file| fs::read_to_string(file).unwrap())
            .collect();
        assert!(!kept.contains("planted"), "{kept}");
    }
}

#[test]
fn only_a_build_that_ends_well_changes_what_is_kept() {
    let machine = Machine::real();
    machine.good();
    let before = machine.installed("");
    machine.has("package-lock.json", &lock("1.0.1"));
    machine.has("composer.lock", r#"{"packages":[ ]}"#);
    machine.real.build.set("exit 1");
    let status = machine.deploy();
    assert_eq!(status.problem, Some(JobProblem::FrontendFailed));
    assert_eq!(packages(&status), (Packages::Changed, Packages::Changed));
    assert_eq!(machine.installed(""), before);

    machine.has("package-lock.json", &lock("1.0.0"));
    machine.has("composer.lock", r#"{"packages":[]}"#);
    machine.real.build.set("");
    assert_eq!(machine.good(), BOTH);
}

/// Each state that a cut can leave, and damage. None of them is used, none stops the build, and the build after it
/// is quick again.
#[test]
fn a_half_is_never_used_and_never_stays() {
    type Case = (&'static str, fn(&Path), Packages);
    let cases: [Case; 6] = [
        // The new file is there, and the list still names the old one, which is gone or not.
        (
            "no list",
            |folder| fs::remove_file(folder.join("frontend.json")).unwrap(),
            Packages::NothingKept,
        ),
        (
            "half a list",
            |folder| fs::write(folder.join("frontend.json"), "{\"files\":").unwrap(),
            Packages::NothingKept,
        ),
        (
            "a list that leads out",
            |folder| {
                let list = r#"{"files":"","tools":"","sha256":"../../../../etc/passwd","used":1}"#;
                fs::write(folder.join("frontend.json"), list).unwrap();
            },
            Packages::NothingKept,
        ),
        (
            "half a file",
            |folder| packed(folder, |bytes| bytes.truncate(bytes.len() / 2)),
            Packages::Unusable,
        ),
        (
            "one other byte",
            |folder| packed(folder, |bytes| bytes[40] ^= 1),
            Packages::Unusable,
        ),
        ("an empty file", |folder| packed(folder, Vec::clear), Packages::Unusable),
    ];
    for (what, damage, why) in cases {
        let machine = Machine::real();
        machine.good();
        let folder = machine.dir.path().join("installed/7");
        damage(&folder);
        fs::write(folder.join("frontend-0.tar.zst"), "from a cut").unwrap();
        fs::write(folder.join(".frontend.json.unfinished"), "from a cut").unwrap();
        assert_eq!(machine.good(), (Packages::Kept, why), "{what}");
        assert_eq!(
            machine.installed("").len(),
            4,
            "{what}: {:?}",
            machine.left("installed/7")
        );
        assert_eq!(machine.good(), BOTH, "{what}");
    }
}

fn packed(folder: &Path, edit: fn(&mut Vec<u8>)) {
    let mut files = list(folder).unwrap().into_iter();
    let file = files.find(|file| file.to_string_lossy().contains("frontend-")).unwrap();
    let mut bytes = fs::read(&file).unwrap();
    edit(&mut bytes);
    fs::write(file, bytes).unwrap();
}

/// A good archive in the place of the right one, as only root could put it there.
#[test]
fn what_is_kept_has_to_be_what_was_packed() {
    let machine = Machine::real();
    machine.good();
    let other = tempfile::tempdir().unwrap();
    fs::create_dir_all(other.path().join("node_modules/esbuild")).unwrap();
    fs::write(other.path().join("node_modules/esbuild/state"), "planted").unwrap();
    let files = machine.installed("frontend-");
    let tar = std::process::Command::new("tar")
        .args(["--zstd", "-cf", files[0].to_str().unwrap(), "node_modules"])
        .current_dir(other.path())
        .status();
    assert!(tar.unwrap().success());
    assert_eq!(machine.good(), (Packages::Kept, Packages::Unusable));
    assert_eq!(machine.said("planted"), 0);
}

#[test]
fn kept_packages_that_do_not_work_are_installed_again_in_the_same_build() {
    let machine = Machine::real();
    machine.good();
    // The sums are right, and what is in the file is not.
    let folder = machine.dir.path().join("installed/7");
    for part in ["php", "frontend"] {
        let about = folder.join(format!("{part}.json"));
        let mut whole: serde_json::Value = serde_json::from_slice(&fs::read(&about).unwrap()).unwrap();
        let sum = hex(Sha256::digest(b"no archive"));
        fs::write(folder.join(format!("{part}-{sum}.tar.zst")), "no archive").unwrap();
        whole["sha256"] = sum.into();
        fs::write(about, whole.to_string()).unwrap();
    }
    assert_eq!(machine.good(), (Packages::Unusable, Packages::Unusable));
    assert_eq!(machine.said("because the kept packages did not work"), 2);
    // Nobody was told before that they were used.
    assert_eq!(machine.said("Used the packages kept"), 0, "{:?}", machine.log());
    assert_eq!(machine.good(), BOTH);
}

/// It can have changed files of the app, so a second try would build something else.
#[test]
fn a_script_of_a_package_that_fails_ends_the_build() {
    for (is_kept, before) in [(false, Packages::NothingKept), (true, Packages::Kept)] {
        let machine = Machine::real();
        if is_kept {
            machine.good();
        }
        fs::write(machine.fakes("no-rebuild"), "").unwrap();
        let status = machine.deploy();
        assert_eq!(status.problem, Some(JobProblem::FrontendPackagesFailed));
        assert_eq!(packages(&status).1, before);
        assert_eq!(
            (machine.said("npm rebuild"), machine.said("npm ci |")),
            (2, 0),
            "{:?}",
            machine.log()
        );
        // `npm ci` alone is what Sokmo fills in, so the panel would not save it.
        assert_eq!(
            machine.said("\"npm ci --foreground-scripts\""),
            1,
            "{:?}",
            machine.log()
        );
        // Whatever the reason was, the next build does not begin with the same ones.
        assert!(machine.installed("frontend").is_empty());
        fs::remove_file(machine.fakes("no-rebuild")).unwrap();
        assert_eq!(machine.good().1, Packages::NothingKept);
        assert_eq!(machine.good(), BOTH);
    }
}

/// Another command would need as much memory.
#[test]
fn a_script_of_a_package_that_had_too_little_memory_gets_no_other_advice() {
    let machine = Machine::real();
    fs::write(machine.fakes("no-rebuild"), "touch ../../../killed").unwrap();
    assert_eq!(machine.deploy().problem, Some(JobProblem::MemoryLimit));
    assert_eq!(machine.said("--foreground-scripts"), 0, "{:?}", machine.log());
}

/// The packages of the last good build had no part in it, and the site may go back to them.
#[test]
fn a_script_of_a_new_package_that_fails_leaves_the_old_ones() {
    let machine = Machine::real();
    machine.good();
    machine.has("package-lock.json", &lock("1.0.1"));
    fs::write(machine.fakes("no-rebuild"), "").unwrap();
    let status = machine.deploy();
    assert_eq!(status.problem, Some(JobProblem::FrontendPackagesFailed));
    assert_eq!(packages(&status).1, Packages::Changed);
    assert_eq!(machine.installed("frontend").len(), 2);
    fs::remove_file(machine.fakes("no-rebuild")).unwrap();
    machine.has("package-lock.json", &lock("1.0.0"));
    assert_eq!(machine.good(), BOTH);
}

/// The packages are installed then, and the release needs nothing else.
#[test]
fn a_step_that_only_packs_never_ends_the_build() {
    for (what, call, code, says) in [
        (
            "no owner",
            ["/usr/bin/chown", "keep-"],
            None,
            "packing them failed: Resource",
        ),
        (
            "no process",
            [SYSTEMD_RUN, "keep-"],
            None,
            "packing them failed: Resource",
        ),
        ("no unit", [SYSTEMD_RUN, "keep-"], Some(226), "packing them was cut off"),
    ] {
        let machine = Machine::real();
        let for_good = false;
        machine.real.refuses.set(Some(Refuses { call, code, for_good }));
        assert_eq!(machine.good(), FIRST, "{what}");
        assert_eq!(machine.said(says), 2, "{what}: {:?}", machine.log());
        assert!(machine.installed("").is_empty(), "{what}");
        machine.real.refuses.set(None);
        assert_eq!((machine.good(), machine.good()), (FIRST, BOTH), "{what}");
    }
}

/// Then systemd ends this process too. Until it does, no other step starts and nothing is called a good build.
#[test]
fn a_stop_while_packages_are_packed_still_ends_the_build() {
    for code in [None, Some(1)] {
        let machine = Machine::real();
        let call = [SYSTEMD_RUN, "keep-node_modules"];
        let for_good = true;
        machine.real.refuses.set(Some(Refuses { call, code, for_good }));
        let (request, work) = machine.request(|work| work.frontend = Some(node::frontend("24")));
        for folder in ["node", "frontend"] {
            fs::create_dir(machine.dir.path().join(folder)).unwrap();
        }
        keep(&machine, machine.dir.path(), &work).unwrap();
        let mut status = super::super::super::restore::tests::status(ID);
        status.kind = request.work.kind();
        let ended = machine.jobs().build(&request).run(&mut status, &work);
        assert!(!matches!(ended, Ok(None)), "{code:?}");
        assert!(machine.left("installed/7").is_empty() && machine.left("ready").is_empty());
    }
}

#[test]
fn memory_that_was_short_while_packing_is_not_why_a_later_step_fails() {
    let machine = Machine::real();
    // The kernel ends all of the step at once.
    let zstd = "#!/bin/bash\ntouch ../../../killed\nkill -9 $(ps -o ppid= -p $PPID)\n";
    fs::write(machine.fakes("zstd"), zstd).unwrap();
    fs::set_permissions(machine.fakes("zstd"), Permissions::from_mode(0o755)).unwrap();
    machine.real.build.set("exit 1");
    let status = machine.deploy();
    assert_eq!(machine.said("packing them was cut off"), 2, "{:?}", machine.log());
    assert_eq!(status.problem, Some(JobProblem::FrontendFailed));
    // One of the build itself still counts.
    machine.real.build.set("touch ../../../killed; exit 1");
    assert_eq!(machine.deploy().problem, Some(JobProblem::MemoryLimit));
}

#[test]
fn a_step_that_never_began_used_no_kept_packages() {
    for (part, packages_after) in [
        ("installed/7/php-", (Packages::Unusable, Packages::Kept)),
        ("installed/7/frontend-", (Packages::Kept, Packages::Unusable)),
    ] {
        let machine = Machine::real();
        machine.good();
        let call = [SYSTEMD_RUN, part];
        let (code, for_good) = (Some(226), false);
        machine.real.refuses.set(Some(Refuses { call, code, for_good }));
        assert_eq!(machine.good(), packages_after, "{part}");
        assert_eq!(machine.said("Used the packages kept"), 1, "{part}");
    }
}

/// The packages are not the reason, so nobody hears of them and they stay, as long as the disk has room.
#[test]
fn a_step_that_is_cut_off_before_it_unpacked_says_nothing_of_kept_packages() {
    for (memory, problem) in [(true, JobProblem::MemoryLimit), (false, JobProblem::DiskSpace)] {
        let machine = Machine::real();
        machine.good();
        if memory {
            machine.events.set("oom 1\noom_kill 1\n");
            let call = [SYSTEMD_RUN, "installed/7/php-"];
            let (code, for_good) = (Some(137), false);
            machine.real.refuses.set(Some(Refuses { call, code, for_good }));
        } else {
            let zstd = "#!/bin/bash\necho 100 >../../../../free; sleep 0.3; exit 1\n";
            fs::write(machine.fakes("zstd"), zstd).unwrap();
            fs::set_permissions(machine.fakes("zstd"), Permissions::from_mode(0o755)).unwrap();
        }
        let status = machine.deploy();
        assert_eq!(status.problem, Some(problem), "{:?}", machine.log());
        assert_eq!(status.build.unwrap().php_packages, None, "{problem:?}");
        assert_eq!(machine.said(Packages::Kept.message()), 0, "{problem:?}");
        assert_eq!(machine.installed("php").len(), if memory { 2 } else { 0 });
        assert_eq!(machine.said("composer install"), 0, "{problem:?}");
    }
}

/// npm goes on without an optional package that it could not get.
#[test]
fn packages_without_one_that_belongs_here_are_not_kept() {
    let machine = Machine::real();
    let mut lock: serde_json::Value = serde_json::from_str(&lock("1.0.0")).unwrap();
    lock["packages"][""]["optionalDependencies"] = serde_json::json!({ "sharp": "1", "fsevents": "1" });
    for (name, os) in [("sharp", "linux"), ("fsevents", "darwin")] {
        lock["packages"][format!("node_modules/{name}")] = serde_json::json!({
            "resolved": "https://registry.example.com/x.tgz", "integrity": "sha512-planted", "optional": true, "os": [os]
        });
    }
    machine.has("package-lock.json", &lock.to_string());
    for _ in 0..2 {
        assert_eq!(machine.good().1, Packages::NothingKept);
        assert_eq!(machine.said("because npm did not install node_modules/sharp"), 1);
        assert!(machine.installed("frontend").is_empty());
    }
    let sharp = "mkdir node_modules/sharp; echo '{}' >node_modules/sharp/package.json";
    fs::write(machine.fakes("after"), sharp).unwrap();
    assert_eq!(machine.good().1, Packages::NothingKept);
    assert_eq!(machine.good(), BOTH);
}

#[test]
fn an_install_that_needs_the_app_runs_in_it_and_keeps_nothing() {
    let machine = Machine::real();
    // Such as a certificate that `.npmrc` names.
    machine
        .real
        .install
        .set("[ -f artisan ] || { echo 'npm error code ENOENT'; exit 1; }");
    assert_eq!(machine.good().1, Packages::NothingKept);
    assert_eq!(
        (machine.said("npm ci --ignore-scripts |"), machine.said("npm ci |")),
        (1, 1)
    );
    assert_eq!(machine.said("state clean ran"), 1);
    assert_eq!(machine.installed("frontend").len(), 0);
    assert_eq!(machine.good(), (Packages::Kept, Packages::NothingKept));
}

#[test]
fn an_install_that_fails_for_a_known_reason_is_not_tried_twice() {
    for (says, problem) in [
        ("Your lockfile needs to be updated", JobProblem::FrontendLockMismatch),
        ("npm error code E401", JobProblem::FrontendSignIn),
        ("npm error code ENOTFOUND", JobProblem::PackagesUnreachable),
        ("FATAL ERROR: JavaScript heap out of memory", JobProblem::MemoryLimit),
    ] {
        let machine = Machine::real();
        let says: &'static str = format!("echo '{says}'; exit 1").leak();
        machine.real.install.set(says);
        let status = machine.deploy();
        assert_eq!(status.problem, Some(problem));
        assert_eq!(
            (machine.said("npm ci --ignore-scripts |"), machine.said("npm ci |")),
            (1, 0)
        );
    }
    // The kernel ended it.
    let machine = Machine::real();
    machine.real.install.set("exit 137");
    machine.events.set("oom 1\noom_kill 1\n");
    assert_eq!(machine.deploy().problem, Some(JobProblem::MemoryLimit));
    assert_eq!(machine.said("npm ci |"), 0);
}

#[test]
fn a_build_can_ask_for_nothing_kept() {
    let machine = Machine::real();
    machine.good();
    let old = machine.dir.path().join("packages/7/old.zip");
    fs::write(&old, "old").unwrap();
    let status = machine.deploy_with(|work| work.fresh = true);
    assert_eq!(status.problem, None);
    assert_eq!(packages(&status), (Packages::Asked, Packages::Asked));
    assert_eq!(machine.said(Packages::Asked.message()), 2, "{:?}", machine.log());
    assert!(!old.exists());
    assert_eq!(machine.good(), BOTH);
}

#[test]
fn a_site_uses_only_its_own_and_takes_them_along() {
    let machine = Machine::real();
    machine.good();
    machine.sites.replace(vec![7, 8]);
    let other = |work: &mut BuildWork| {
        work.site = 8;
        work.owner = "owner-8".into();
    };
    let status = machine.deploy_with(other);
    assert_eq!(packages(&status), FIRST);
    assert_eq!(machine.left("installed").len(), 2);
    forget(machine.dir.path(), 7).unwrap();
    assert_eq!(machine.left("installed"), ["8"]);
    // Its removal did not come to its end.
    fs::create_dir(machine.dir.path().join("installed/old-7")).unwrap();
    machine.sites.replace(vec![7]);
    tidy(&machine, machine.dir.path()).unwrap();
    assert!(machine.left("installed").is_empty());
}

/// The site goes while its build runs.
#[test]
fn nothing_comes_back_for_a_site_that_is_gone() {
    let machine = Machine::real();
    machine.real.build.set("rm -rf ../../../installed/7");
    let status = machine.deploy();
    assert_eq!(status.problem, None);
    assert!(machine.left("installed").is_empty());
    assert_eq!(
        machine.said("Could not keep the installed packages"),
        2,
        "{:?}",
        machine.log()
    );
}

#[test]
fn packages_with_a_link_that_leads_out_are_not_kept() {
    let machine = Machine::real();
    fs::write(machine.fakes("after"), "ln -s ../../../etc node_modules/out").unwrap();
    assert_eq!(machine.good(), FIRST);
    assert_eq!(machine.said("because of a link in them"), 1);
    assert_eq!(
        (machine.installed("php").len(), machine.installed("frontend").len()),
        (2, 0)
    );
}

#[test]
fn a_link_counts_only_when_it_surely_stays() {
    for (link, stays) in [
        ("pkg/file", true),
        ("../a/file", true),
        ("../../top", true),
        ("../../../out", false),
        ("/etc/passwd", false),
        // Through another link, this could be anywhere.
        ("pkg/../../../../out", false),
        ("pkg/../file", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("a/b/pkg")).unwrap();
        assert!(stays_inside(dir.path()).unwrap());
        std::os::unix::fs::symlink(link, dir.path().join("a/b/link")).unwrap();
        assert_eq!(stays_inside(dir.path()).unwrap(), stays, "{link}");
    }
    let dir = tempfile::tempdir().unwrap();
    let pipe = dir.path().join("pipe");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(pipe)
            .status()
            .unwrap()
            .success()
    );
    assert!(!stays_inside(dir.path()).unwrap());
    // A file with two names: the other one can be anywhere.
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("one"), "").unwrap();
    assert!(stays_inside(dir.path()).unwrap());
    fs::hard_link(dir.path().join("one"), dir.path().join("two")).unwrap();
    assert!(!stays_inside(dir.path()).unwrap());
}

/// What the script of a step packs, the command of the agent unpacks.
#[test]
fn what_was_packed_comes_back_whole() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("app/node_modules");
    let long = format!("{}/{}", "deep".repeat(30), "name".repeat(40));
    let files = [
        ("vite/index.js", "code"),
        (".bin/own", "#!/bin/sh"),
        (".package-lock.json", "{}"),
        ("empty.js", ""),
        ("na\u{ef}ve file.js", "code"),
        (long.as_str(), "code"),
        // In a package this is nothing special, and neither is the link below.
        (
            "lfs/pointer",
            "version https://git-lfs.github.com/spec/v1\noid sha256:1",
        ),
        ("public/index.js", "code"),
    ];
    for (name, text) in files {
        fs::create_dir_all(from.join(name).parent().unwrap()).unwrap();
        fs::write(from.join(name), text).unwrap();
    }
    fs::create_dir(from.join("empty")).unwrap();
    fs::set_permissions(from.join(".bin/own"), Permissions::from_mode(0o755)).unwrap();
    let to = format!("../{long}");
    std::os::unix::fs::symlink(&to, from.join(".bin/long")).unwrap();
    std::os::unix::fs::symlink("../vite", from.join("public/storage")).unwrap();
    assert!(stays_inside(&from).unwrap());
    fs::create_dir(dir.path().join("keep")).unwrap();
    let script = Part::Frontend
        .pack()
        .replace(installed::NEW, dir.path().join("keep").to_str().unwrap());
    let mut shell = std::process::Command::new("/bin/bash");
    assert!(
        shell
            .args(["-c", &script])
            .current_dir(dir.path().join("app"))
            .status()
            .unwrap()
            .success()
    );

    let archive = list(&dir.path().join("keep")).unwrap().remove(0);
    let plain = std::process::Command::new("zstd")
        .arg("-dcq")
        .arg(archive)
        .output()
        .unwrap()
        .stdout;
    let back = dir.path().join("back");
    fs::create_dir(&back).unwrap();
    installed::unpack_into(plain.as_slice(), &back).unwrap();
    for (name, text) in files {
        assert_eq!(fs::read_to_string(back.join(name)).unwrap(), text, "{name}");
        let mode = |folder: &Path| fs::metadata(folder.join(name)).unwrap().permissions().mode();
        assert_eq!(mode(&back), mode(&from), "{name}");
    }
    assert_eq!(fs::read_link(back.join(".bin/long")).unwrap(), Path::new(&to));
    assert_eq!(
        fs::read_link(back.join("public/storage")).unwrap(),
        Path::new("../vite")
    );
    assert!(back.join("empty").is_dir());
    let count = |folder: &Path| {
        let mut find = std::process::Command::new("find");
        find.arg(".").current_dir(folder).output().unwrap().stdout.len()
    };
    assert_eq!(count(&back), count(&from));
    // A cut, or a folder that is not empty.
    assert!(installed::unpack_into(&plain[..plain.len() / 2], &dir.path().join("half")).is_err());
    assert!(installed::unpack_into(plain.as_slice(), &back).is_err());
}

#[test]
fn packages_that_are_too_large_are_left_out_and_the_build_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("app/node_modules")).unwrap();
    let noise: Vec<u8> = (0..200_000_u32)
        .flat_map(|n| Sha256::digest(n.to_le_bytes())[..4].to_vec())
        .collect();
    fs::write(dir.path().join("app/node_modules/noise"), noise).unwrap();
    let limit = format!("ulimit -f {};", KEPT_INSTALLED * 1024);
    for (blocks, kept) in [(2000, 1), (100, 0)] {
        let keep = dir.path().join(format!("keep-{blocks}"));
        fs::create_dir(&keep).unwrap();
        let script = Part::Frontend.pack().replace(installed::NEW, keep.to_str().unwrap());
        assert!(script.contains(&limit));
        let script = script.replace(&limit, &format!("ulimit -f {blocks};"));
        let mut shell = std::process::Command::new("/bin/bash");
        let done = shell
            .args(["-c", &script])
            .current_dir(dir.path().join("app"))
            .output()
            .unwrap();
        assert!(done.status.success());
        assert_eq!(list(&keep).unwrap().len(), kept);
        assert_eq!(String::from_utf8_lossy(&done.stdout).contains("not kept"), kept == 0);
    }
}

#[test]
fn a_disk_with_little_room_keeps_nothing_and_still_builds() {
    let machine = Machine::real();
    // A tenth stays free, and the largest build needs 1,600 MB more.
    let room = |free| Room {
        size: 50 * GIB,
        free,
        files: Some(1_000_000),
    };
    machine.good();
    machine.room.set(room(5 * GIB + 1600 * MIB));
    assert_eq!(machine.good(), BOTH);
    machine.room.set(room(5 * GIB + 1599 * MIB));
    tidy(&machine, machine.dir.path()).unwrap();
    assert!(machine.left("installed/7").is_empty());

    // It gets short while the build runs, with room enough for the build itself.
    let machine = Machine::real();
    machine.good();
    fs::write(machine.dir.path().join("free"), "100000").unwrap();
    machine.has("composer.lock", r#"{"packages":[ ]}"#);
    machine.has("package-lock.json", &lock("1.0.1"));
    let composer = "#!/bin/sh\nmkdir -p vendor; echo x >vendor/autoload.php; echo 5320 >../../../free\n";
    fs::write(machine.fakes("composer"), composer).unwrap();
    let status = machine.deploy();
    assert_eq!(status.problem, None, "{:?}", machine.log());
    assert_eq!(packages(&status), (Packages::Changed, Packages::DiskSpace));
}

/// A tenth of the disk stays free: 5120 MB. Packed packages can have 250 MB.
#[test]
fn a_disk_that_gets_short_costs_the_kept_packages_and_not_the_build() {
    const ENOUGH: &str = "100000";
    for (what, install, packing, build, left) in [
        ("after the install", "echo 5320 >../../../free", "", "", 0),
        (
            "while they are packed",
            "",
            "echo 100000 >../../../free-later; echo 100 >../../../new; mv ../../../new ../../../free",
            "",
            0,
        ),
        (
            "in the build script",
            "",
            "",
            "echo 100000 >../../../free-later; echo 100 >../../../new; mv ../../../new ../../../free",
            0,
        ),
        ("never", "", "", "", 4),
    ] {
        let machine = Machine::real();
        fs::write(machine.dir.path().join("free"), ENOUGH).unwrap();
        machine.real.install.set(install);
        machine.real.build.set(build);
        let zstd = format!("#!/bin/bash\n{packing}\nexec {} \"$@\"\n", really::program("zstd"));
        fs::write(machine.fakes("zstd"), zstd).unwrap();
        fs::set_permissions(machine.fakes("zstd"), Permissions::from_mode(0o755)).unwrap();
        let status = machine.deploy();
        assert_eq!(status.problem, None, "{what}: {:?}", machine.log());
        assert_eq!(packages(&status), FIRST, "{what}");
        assert_eq!(
            machine.said("not kept for the next build, because the disk has too little room") > 0,
            left == 0,
            "{what}: {:?}",
            machine.log()
        );
        let frontend = machine.installed("frontend").len();
        assert_eq!(frontend, if left == 0 { 0 } else { 2 }, "{what}");
        assert!(machine.left("work").is_empty(), "{what}");
    }
}

#[test]
fn the_packages_that_were_not_used_for_the_longest_time_go_first() {
    let machine = Machine::new();
    let root = machine.dir.path();
    let add = |site: u64, part: &str, used: u64, size: u64| {
        let folder = root.join(format!("installed/{site}"));
        fs::create_dir_all(&folder).unwrap();
        let sum = format!("{:064x}", site * 1000 + used);
        let whole = serde_json::json!({ "files": "", "tools": "", "sha256": sum, "used": used });
        fs::write(folder.join(format!("{part}.json")), whole.to_string()).unwrap();
        // It takes no room on the disk of this test.
        File::create(folder.join(format!("{part}-{sum}.tar.zst")))
            .unwrap()
            .set_len(size)
            .unwrap();
    };
    let sites = || {
        let mut left: Vec<_> = (1..=4)
            .flat_map(|site| {
                let folder = format!("installed/{site}");
                let names = if root.join(&folder).exists() {
                    machine.left(&folder)
                } else {
                    Vec::new()
                };
                names
                    .into_iter()
                    .filter(|name| name.ends_with(".json"))
                    .map(move |name| format!("{site} {name}"))
            })
            .collect();
        left.sort();
        left
    };
    for (site, part, used) in [(1, "frontend", 40), (1, "php", 10), (2, "frontend", 20), (3, "php", 30)] {
        add(site, part, used, 400 * MIB);
    }
    let room = |size, free| Room {
        size,
        free,
        files: None,
    };
    let tidy = |room: Room, needed| installed::tidy(root, &room, needed, &|_| false).unwrap();
    // A small disk gives 1 GB to all of them.
    tidy(room(20 * GIB, 10 * GIB), 0);
    assert_eq!(sites(), ["1 frontend.json", "3 php.json"]);
    assert_eq!(machine.left("installed/2").len(), 0);
    // 100 MB more have to be free.
    tidy(room(100 * GIB, GIB), GIB + 100 * MIB);
    assert_eq!(sites(), ["1 frontend.json"]);
    tidy(room(100 * GIB, 0), 50 * GIB);
    assert!(sites().is_empty());
}
