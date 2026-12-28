//! The two steps of the frontend. Their scripts run here for real, with small programs in the place of npm,
//! pnpm, Yarn and Bun.

use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

use sokmo_engine::build::{Frontend, PackageManager, Packages};

use super::node::{WITH, frontend};
use super::*;

impl Machine {
    fn with_frontend(&self, edit: impl FnOnce(&mut Frontend)) -> JobStatus {
        let mut frontend = frontend("24");
        edit(&mut frontend);
        self.build(|work| work.frontend = Some(frontend))
    }

    /// One step ends like this, and the ones before it are good.
    fn ends(&self, at: usize, act: Act) {
        let mut steps = WITH;
        steps[at] = act;
        self.steps.replace(steps[..=at].iter().copied().collect());
    }
}

#[test]
fn a_frontend_is_built_after_the_app_is_prepared_and_before_packing() {
    let machine = Machine::new();
    let status = machine.with_node("24");
    assert_eq!(status.problem, None, "{:?}", machine.log());
    let report = status.build.unwrap();
    assert!(report.release.is_some());
    assert_eq!(
        report.steps.iter().map(|step| step.step).collect::<Vec<_>>(),
        [
            JobStep::GettingCode,
            JobStep::InstallingPackages,
            JobStep::PreparingApp,
            JobStep::InstallingFrontend,
            JobStep::BuildingFrontend,
            JobStep::PackingRelease
        ]
    );
    assert_eq!(
        machine.log(),
        [
            "4 files",
            "Composer 2.11.4, PHP 8.5",
            Packages::Unclear.message(),
            "Installing",
            &format!("$ {INSTALL}"),
            "Discovering",
            "Getting Node.js 24.24.0",
            "Node.js 24.24.0",
            Packages::Unclear.message(),
            "added 238 packages",
            "$ npm run build",
            "built in 2s",
            "PHP 8.5.14",
            "The release has 0 KB."
        ]
    );
    assert_eq!(machine.left("frontend/7/npm"), ["kept"]);
    assert!(machine.left("work").is_empty());
    forget(machine.dir.path(), 7).unwrap();
    assert!(machine.left("frontend").is_empty() && machine.left("packages").is_empty());
}

#[test]
fn only_the_first_step_changes_what_is_kept_and_nobody_changes_node() {
    let machine = Machine::new();
    machine.with_node("24");
    let units = machine.units();
    let root = machine.dir.path().display();
    let sees = |at: usize, text: String| units[at].contains(&text);
    let (kept, manager) = (
        format!("{root}/frontend/7/npm:/var/build/frontend"),
        format!("{root}/work/{ID}/manager:/var/build/manager"),
    );
    for at in [3, 4] {
        assert!(sees(
            at,
            format!("BindReadOnlyPaths={root}/node/24.24.0:/var/build/node")
        ));
        assert!(sees(
            at,
            "--setenv=PATH=/var/build/manager/bin:/var/build/node/bin:/var/build/bin:".into()
        ));
        // The build script runs `php artisan`.
        assert!(sees(at, "BindReadOnlyPaths=/etc/php/8.5/cli:".into()));
        assert_eq!(units[at].matches("--setenv=PATH=").count(), 1);
    }
    for folder in [&kept, &manager] {
        assert!(sees(3, format!("BindPaths={folder}")) && !sees(3, format!("BindReadOnlyPaths={folder}")));
        assert!(sees(4, format!("BindReadOnlyPaths={folder}")) && !sees(4, format!("BindPaths={folder}")));
    }
    for at in [0, 1, 2, 5] {
        assert!(!sees(at, "/var/build/node".into()) && !sees(at, "/var/build/frontend".into()));
    }
    assert!(units[0].ends_with("/usr/sbin/sokmo-agent build fetch frontend"));
    assert!(units[5].contains("! -name node_modules ! -name .yarn "));
}

#[test]
fn without_a_frontend_nothing_new_is_there() {
    let machine = Machine::new();
    let status = machine.build(|_| {});
    assert!(!machine.dir.path().join("node").exists() && !machine.dir.path().join("frontend").exists());
    let units = machine.units();
    assert!(units[0].ends_with("/usr/sbin/sokmo-agent build fetch"));
    assert!(units[3].ends_with(PACK));
    assert!(
        !machine
            .calls
            .borrow()
            .iter()
            .any(|call| call.contains("node") && !call.contains("node_modules"))
    );
    let answer = serde_json::to_string(&status).unwrap();
    assert!(!answer.contains("\"node\""), "{answer}");
}

#[test]
fn values_and_commands_travel_on_standard_input_and_only_to_their_step() {
    let machine = Machine::new();
    machine.steps.replace(WITH.into());
    // A shell repeats a line that it cannot read.
    machine.steps.borrow_mut()[3] = "cat";
    machine.steps.borrow_mut()[4] = "tr '\\0' '\\n'";
    let status = machine.with_frontend(|frontend| {
        frontend.install = Some("npm ci --planted-install".into());
        frontend.build = Some("npm run build -- --planted-build".into());
        frontend.values.insert("VITE_NAME".into(), "planted-value".into());
    });
    assert_eq!(status.problem, None);
    let inputs = machine.inputs.borrow();
    let at = |word: &str| -> Vec<_> { (0..inputs.len()).filter(|at| inputs[*at].contains(word)).collect() };
    // nft, the code, Composer, the scripts of the app, the packages, the build and nothing for packing.
    assert_eq!(inputs.len(), 7);
    assert_eq!(
        (at("planted-install"), at("planted-build"), at("planted-value")),
        (vec![4], vec![5], vec![5])
    );
    assert_eq!(inputs[5], "VITE_NAME=planted-value\0\0npm run build -- --planted-build");
    for call in machine.calls.borrow().iter() {
        assert!(!call.contains("planted-"), "{call}");
    }
    let log = machine.log();
    assert!(
        !log.iter()
            .any(|line| line.contains("planted-install") || line.contains("planted-build")),
        "{log:?}"
    );
    for line in [
        "Running your install command for the frontend",
        "Running your build command",
    ] {
        assert!(log.iter().any(|said| said == line), "{log:?}");
    }
}

#[test]
fn a_disk_or_a_memory_too_small_for_a_frontend_stops_only_such_a_build() {
    let room = |free: u64, files: u64| Room {
        size: 50 * GIB,
        free,
        files: Some(files),
    };
    // 5 GB stay free, and a build needs 600 MB or 1,600 MB beyond that.
    for (small, problem) in [
        (room(5 * GIB + 1599 * MIB, 1_000_000), JobProblem::DiskSpace),
        (room(20 * GIB, 109_999), JobProblem::DiskFiles),
    ] {
        let machine = Machine::new();
        machine.room.set(small);
        assert_eq!(machine.build(|_| {}).problem, None);
        let status = machine.with_node("24");
        assert_eq!(status.problem, Some(problem));
        assert!(machine.nodejs.answered().is_empty());
    }
    let machine = Machine::new();
    machine.room.set(room(5 * GIB + 1600 * MIB, 110_000));
    assert_eq!(machine.with_node("24").problem, None);

    // 100 MiB of it stay for the server.
    let machine = Machine::new();
    machine.meminfo.set("MemAvailable: 600000 kB\nSwapFree: 0 kB\n");
    assert_eq!(machine.build(|_| {}).problem, None);
    let status = machine.with_node("24");
    assert_eq!(status.problem, Some(JobProblem::ServerMemory));
    let report = status.build.unwrap();
    assert_eq!((report.free_mib, report.needed_mib), (Some(485), Some(500)));
}

#[test]
fn each_reason_is_the_one_that_the_programs_say() {
    let install: [(Act, JobProblem); 19] = [
        (
            "echo 'npm error `npm ci` can only install packages when your package.json and package-lock.json or \
             npm-shrinkwrap.json are in sync.'; exit 1",
            JobProblem::FrontendLockMismatch,
        ),
        (
            "echo 'Error: ERR_PNPM_OUTDATED_LOCKFILE'; exit 1",
            JobProblem::FrontendLockMismatch,
        ),
        (
            "echo 'error Your lockfile needs to be updated, but yarn was run with `--frozen-lockfile`.'; exit 1",
            JobProblem::FrontendLockMismatch,
        ),
        (
            "echo 'YN0028: The lockfile would have been modified by this install'; exit 1",
            JobProblem::FrontendLockMismatch,
        ),
        (
            "echo 'error: lockfile had changes, but lockfile is frozen'; exit 1",
            JobProblem::FrontendLockMismatch,
        ),
        ("echo 'npm error code E401'; exit 1", JobProblem::FrontendSignIn),
        (
            "echo ' ERR_PNPM_FETCH_403  GET https://npm.example.com/x'; exit 1",
            JobProblem::FrontendSignIn,
        ),
        (
            "echo 'error Error: https://npm.example.com/x: Request \"x\" returned a 403'; exit 1",
            JobProblem::FrontendSignIn,
        ),
        (
            "echo 'YN0041: x: Invalid authentication (as an anonymous user)'; exit 1",
            JobProblem::FrontendSignIn,
        ),
        (
            "echo 'error: GET https://npm.example.com/x - 401'; exit 1",
            JobProblem::FrontendSignIn,
        ),
        (
            "echo 'npm error code ENOTFOUND'; exit 1",
            JobProblem::PackagesUnreachable,
        ),
        ("echo 'dns error'; exit 1", JobProblem::PackagesUnreachable),
        (
            "echo 'npm error code ENOTFOUND'; exit 90",
            JobProblem::PackagesUnreachable,
        ),
        (
            "echo 'npm error code ETARGET'; exit 90",
            JobProblem::PackageManagerFailed,
        ),
        (
            "echo 'npm error code ELIFECYCLE'; exit 1",
            JobProblem::FrontendPackagesFailed,
        ),
        // Not the words of Bun, and not a reason.
        ("echo 'chapter 3 - 401'; exit 1", JobProblem::FrontendPackagesFailed),
        (
            "echo 'node: error while loading shared libraries: libatomic.so.1: cannot open shared object file'; exit 90",
            JobProblem::NodeLibrary,
        ),
        (
            "echo 'FATAL ERROR: JavaScript heap out of memory'; exit 1",
            JobProblem::MemoryLimit,
        ),
        // What it says matters only when it failed. This one ended without a word.
        ("exit 1", JobProblem::FrontendPackagesFailed),
    ];
    for (act, problem) in install {
        let machine = Machine::new();
        machine.ends(3, act);
        assert_eq!(machine.with_frontend(|_| {}).problem, Some(problem), "{act}");
    }
    for (act, problem) in [
        (
            "echo 'npm error Missing script: \"build\"'; exit 1",
            JobProblem::FrontendFailed,
        ),
        // The words of the first step are no reason in the second one.
        ("echo ENOTFOUND; exit 1", JobProblem::FrontendFailed),
        (
            "echo 'FATAL ERROR: JavaScript heap out of memory'; exit 134",
            JobProblem::MemoryLimit,
        ),
    ] {
        let machine = Machine::new();
        machine.ends(4, act);
        assert_eq!(machine.with_frontend(|_| {}).problem, Some(problem), "{act}");
    }
    let machine = Machine::new();
    machine.steps.replace(WITH.into());
    machine.steps.borrow_mut()[3] = "echo 'npm warn ENOTFOUND, YN0028, libatomic.so.1'";
    assert_eq!(machine.with_frontend(|_| {}).problem, None);
}

#[test]
fn what_is_kept_has_a_limit_and_belongs_to_one_package_manager() {
    let machine = Machine::new();
    machine.with_node("24");
    machine.ends(3, "echo store > ../../../frontend/7/pnpm/kept; exit 1");
    machine.with_frontend(|frontend| frontend.manager = PackageManager::Pnpm);
    // npm warns about a setting of pnpm.
    let units = machine.units();
    let stores = units
        .iter()
        .map(|unit| unit.matches("store_dir=/var/build/frontend/store").count());
    assert_eq!(stores.collect::<Vec<_>>(), [0, 0, 0, 0, 0, 0, 0, 0, 0, 2]);
    assert_eq!(machine.left("frontend/7"), ["pnpm"]);

    // Holes take no room on the disk of whoever runs this.
    let large = |path: &str| {
        let path = machine.dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create(path).unwrap().set_len(700 * MIB).unwrap();
    };
    large("frontend/7/pnpm/one");
    tidy(&machine, machine.dir.path()).unwrap();
    assert_eq!(machine.left("frontend/7/pnpm").len(), 2);
    // A store of pnpm with a part missing is broken, and npm gets one file again.
    for manager in ["pnpm", "npm"] {
        large(&format!("frontend/7/{manager}/one"));
        large(&format!("frontend/7/{manager}/two"));
    }
    large("frontend/8/npm/one");
    tidy(&machine, machine.dir.path()).unwrap();
    assert_eq!(machine.left("frontend"), ["7"]);
    assert_eq!(machine.left("frontend/7"), ["npm"]);
    assert_eq!(machine.left("frontend/7/npm").len(), 1);
}

#[test]
fn the_report_says_which_lock_file_was_there_before_the_packages() {
    let report = |act: Act, edit: fn(&mut Frontend)| {
        let machine = Machine::new();
        machine.steps.replace(WITH.into());
        machine.steps.borrow_mut()[2] = act;
        // It writes one, as `npm install` does.
        machine.steps.borrow_mut()[3] = "touch package-lock.json";
        let status = machine.with_frontend(edit);
        assert_eq!(status.problem, None);
        let install = machine.units()[3].clone();
        (status.build.unwrap().lock_file, install)
    };
    for (act, file) in [
        ("echo {} > package-lock.json", "package-lock.json"),
        ("echo {} > npm-shrinkwrap.json", "npm-shrinkwrap.json"),
        ("touch other; ln -s other package-lock.json", "package-lock.json"),
        ("true", ""),
        // A folder, a link to nothing, and one that leads out of the app.
        ("mkdir package-lock.json; ln -s nothing npm-shrinkwrap.json", ""),
        ("ln -s ../../../jobs/*.json npm-shrinkwrap.json", ""),
    ] {
        let (lock, install) = report(act, |_| {});
        assert_eq!(lock.as_deref(), Some(file), "{act}");
        // `npm install` stands in the script too, where it gets a package manager.
        assert_eq!(install.ends_with(" npm ci"), !file.is_empty(), "{act}: {install}");
    }
    let (lock, _) = report("echo {} > package-lock.json", |frontend| {
        frontend.install = Some("cd frontend && npm ci".into());
    });
    assert_eq!(lock, None);
}

/// What is left of a store after a cut is smaller than the limit, and broken.
#[test]
fn a_cut_while_a_store_goes_leaves_nothing_that_a_build_uses() {
    let machine = Machine::new();
    machine.steps.replace(WITH.into());
    machine.steps.borrow_mut()[3] = "true";
    machine.with_frontend(|frontend| frontend.manager = PackageManager::Pnpm);
    let store = machine.dir.path().join("frontend/7/pnpm");
    for name in ["one", "two"] {
        File::create(store.join(name)).unwrap().set_len(700 * MIB).unwrap();
    }
    // Nobody but root can remove what is in this folder, so the removal ends in the middle.
    let stuck = store.join("stuck");
    fs::create_dir(&stuck).unwrap();
    fs::write(stuck.join("file"), "").unwrap();
    fs::set_permissions(&stuck, Permissions::from_mode(0o500)).unwrap();
    let _ = tidy(&machine, machine.dir.path());
    assert!(!store.exists(), "{:?}", machine.left("frontend/7/pnpm"));

    // What the cut left goes with the next look, and never counts as a store.
    for left in machine.left("frontend/7") {
        let stuck = machine.dir.path().join("frontend/7").join(left).join("stuck");
        fs::set_permissions(stuck, Permissions::from_mode(0o700)).unwrap();
    }
    tidy(&machine, machine.dir.path()).unwrap();
    assert!(
        machine.left("frontend/7").is_empty(),
        "{:?}",
        machine.left("frontend/7")
    );
}

/// The app went to another package manager and back, or its site was removed, with a cut in the middle.
#[test]
fn every_store_goes_under_another_name_first() {
    let removals: [fn(&Machine); 2] = [
        |machine| {
            let (_, work) = machine.request(|work| work.frontend = Some(frontend("24")));
            assert!(keep(machine, machine.dir.path(), &work).is_err());
        },
        |machine| assert!(forget(machine.dir.path(), 7).is_err()),
    ];
    for (at, remove) in removals.into_iter().enumerate() {
        let machine = Machine::new();
        machine.steps.replace(WITH.into());
        machine.steps.borrow_mut()[3] =
            "mkdir ../../../frontend/7/pnpm/stuck; touch ../../../frontend/7/pnpm/stuck/file";
        machine.with_frontend(|frontend| frontend.manager = PackageManager::Pnpm);
        let store = machine.dir.path().join("frontend/7/pnpm");
        // Only root can remove what is in it. As root, nothing is cut and nothing can be seen here.
        fs::set_permissions(store.join("stuck"), Permissions::from_mode(0o500)).unwrap();
        if fs::File::create(store.join("stuck/other")).is_ok() {
            return;
        }
        remove(&machine);
        assert!(!store.exists(), "{at}");
        let (old, stuck) = [("frontend/7/old-pnpm", "stuck"), ("frontend/old-7", "pnpm/stuck")][at];
        let stuck = machine.dir.path().join(old).join(stuck);
        fs::set_permissions(stuck, Permissions::from_mode(0o700)).unwrap();
        // The site is still there, because its removal did not end.
        tidy(&machine, machine.dir.path()).unwrap();
        assert!(!machine.dir.path().join(old).exists(), "{at}");
    }
}

/// Packs a real app with the real command, but for the place of the archive. Returns what is in it.
fn packed(command: &[String], files: &[&str]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let (app, bin, out) = (dir.path().join("app"), dir.path().join("bin"), dir.path().join("out"));
    for folder in [&app, &bin, &out] {
        fs::create_dir(folder).unwrap();
    }
    let always = [
        "artisan",
        "public/index.php",
        "vendor/autoload.php",
        "public/build/manifest.json",
    ];
    for file in always.iter().chain(files) {
        let file = app.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "text").unwrap();
    }
    fs::write(bin.join("php"), "#!/bin/sh\necho PHP 8.5.14\n").unwrap();
    fs::set_permissions(bin.join("php"), Permissions::from_mode(0o755)).unwrap();
    let (script, before) = command.split_last().unwrap();
    let done = Command::new(&before[0])
        .args(&before[1..])
        .arg(script.replace(OUT, out.to_str().unwrap()))
        .current_dir(&app)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    let list = Command::new("tar").arg("-tzf").arg(out.join(RELEASE)).output().unwrap();
    let list = String::from_utf8(list.stdout).unwrap();
    let names = list.lines().filter(|name| !name.ends_with('/'));
    let mut names: Vec<_> = names.map(|name| name.trim_start_matches("./").to_owned()).collect();
    names.retain(|name| !always.contains(&name.as_str()) && name != ".sokmo-built-with");
    names.sort();
    names
}

/// The command of the last step, as systemd gets it.
fn packing(machine: &Machine) -> Vec<String> {
    let units = machine.units();
    let (_, script) = units.last().unwrap().split_once(" -c ").unwrap();
    ["/bin/bash", "-o", "pipefail", "-c", script].map(String::from).to_vec()
}

#[test]
fn packages_of_a_frontend_in_a_folder_are_not_in_the_release() {
    let stay = [
        "frontend/package.json",
        "frontend/src/node_modules.ts",
        // A package of PHP published its files, and the app serves them.
        "public/vendor/chart/node_modules/chart/index.js",
        "vendor/acme/chart/dist/node_modules/chart/index.js",
        "vendor/acme/chart/.yarn/file",
    ];
    let go = [
        "node_modules/vite/index.js",
        ".yarn/cache/vite.zip",
        "frontend/node_modules/vite/index.js",
        "frontend/node_modules/vite/node_modules/esbuild/index.js",
        "frontend/.yarn/cache/vite.zip",
        "packages/admin/ui/node_modules/vite/index.js",
        "packages/admin/vendor/node_modules/vite/index.js",
    ];
    let files = [&stay[..], &go].concat();
    let machine = Machine::new();
    assert_eq!(machine.with_node("24").problem, None);
    assert_eq!(packed(&packing(&machine), &files), sorted(&stay));

    // Without a frontend it is the command as it always was, and nothing below the first level is left out.
    let machine = Machine::new();
    machine.build(|_| {});
    let command = packing(&machine);
    assert_eq!(command[4], PACK);
    let all: Vec<_> = files
        .into_iter()
        .filter(|file| *file != "node_modules/vite/index.js")
        .collect();
    assert_eq!(packed(&command, &all), sorted(&all));
}

fn sorted(names: &[&str]) -> Vec<String> {
    let mut names: Vec<_> = names.iter().map(|name| (*name).to_owned()).collect();
    names.sort();
    names
}

/// Runs a script of a step in a folder with these files, with programs that say how they were called.
fn shell(command: &[String], files: &[(&str, &str)], input: &str) -> (i32, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let (app, bin) = (dir.path().join("app"), dir.path().join("bin"));
    fs::create_dir(&app).unwrap();
    fs::create_dir(&bin).unwrap();
    for (name, text) in files {
        fs::write(app.join(name), text).unwrap();
    }
    for name in ["npm", "pnpm", "yarn", "bun"] {
        let program = bin.join(name);
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in\n--version) echo ${{FAKE:-1.2.3}} ;;\n*@99*) echo no such version; exit 1 ;;\n\
             *) echo \"{name} $* cache=${{YARN_CACHE_FOLDER:-none}}\" ;;\nesac\n"
        );
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
    }
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        .current_dir(&app)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("FAKE", if input.contains("four") { "4.19.0" } else { "1.2.3" })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    io::Write::write_all(&mut child.stdin.take().unwrap(), input.as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    let said = String::from_utf8(done.stdout).unwrap();
    (done.status.code().unwrap(), said.lines().map(String::from).collect())
}

/// The command of a step, as systemd gets it.
fn script(at: usize, edit: impl FnOnce(&mut Frontend)) -> (Vec<String>, String) {
    script_with(at, &[("package-lock.json", "{}")], edit)
}

fn script_with(at: usize, files: &[(&str, &str)], edit: impl FnOnce(&mut Frontend)) -> (Vec<String>, String) {
    let mut frontend = frontend("24");
    edit(&mut frontend);
    let command = match at {
        3 => {
            let locks = frontend.manager.lock_files();
            super::super::frontend::install_command(&frontend, files.iter().any(|(file, _)| locks.contains(file)))
        }
        _ => super::super::frontend::build_command().to_vec(),
    };
    (command, super::super::frontend::input(&frontend))
}

#[test]
fn each_manager_is_got_in_its_version_and_follows_its_lock_file() {
    let get = |package: &str| {
        format!(
            "npm install --global --prefix /var/build/manager --allow-scripts=pnpm,bun --loglevel=error {package} \
             cache=none"
        )
    };
    let said = |manager: PackageManager, version: Option<&str>, files: &[(&str, &str)]| {
        let (command, _) = script_with(3, files, |frontend| {
            frontend.manager = manager;
            frontend.manager_version = version.map(String::from);
        });
        let (code, said) = shell(&command, files, "");
        assert_eq!(code, 0, "{said:?}");
        said
    };
    let npm = |file| said(PackageManager::Npm, None, &[(file, "{}")]);
    for lock in ["package-lock.json", "npm-shrinkwrap.json"] {
        assert_eq!(npm(lock), ["npm 1.2.3", "$ npm ci", "npm ci cache=none"]);
    }
    assert_eq!(
        npm("yarn.txt"),
        ["npm 1.2.3", "$ npm install", "npm install cache=none"]
    );
    assert_eq!(
        said(PackageManager::Npm, Some("11.6.0"), &[])[..2],
        ["Getting npm@11.6.0".to_owned(), get("npm@11.6.0")]
    );
    assert_eq!(
        said(PackageManager::Pnpm, Some("10.4.1"), &[("pnpm-lock.yaml", "")]),
        [
            "Getting pnpm@10.4.1",
            &get("pnpm@10.4.1"),
            "pnpm 1.2.3",
            "$ pnpm install --frozen-lockfile",
            "pnpm install --frozen-lockfile cache=none"
        ]
    );
    assert_eq!(
        said(PackageManager::Pnpm, None, &[])[3],
        "$ pnpm install --no-frozen-lockfile"
    );
    for lock in ["bun.lock", "bun.lockb"] {
        let said = said(PackageManager::Bun, None, &[(lock, "")]);
        assert_eq!(
            (&said[1], said[3].as_str()),
            (&get("bun@1"), "$ bun install --frozen-lockfile")
        );
    }
    // Yarn 1 has another variable for what it keeps.
    let old = [("yarn.lock", "# yarn lockfile v1\n")];
    let said_old = said(PackageManager::Yarn, None, &old);
    assert_eq!(said_old[1], get("yarn@1"));
    assert_eq!(
        said_old[4],
        "yarn install --frozen-lockfile cache=/var/build/frontend/classic"
    );
    // The file itself says that a newer one made it.
    let new = [("yarn.lock", "# This file is generated\n\n__metadata:\n  version: 8\n")];
    let said_new = said(PackageManager::Yarn, None, &new);
    assert_eq!(
        (&said_new[1], said_new[3].as_str()),
        (&get("@yarnpkg/cli-dist@4"), "$ yarn install --immutable")
    );
    let exact = said(PackageManager::Yarn, Some("3.6.4"), &new);
    assert_eq!(
        (&exact[1], exact[3].as_str()),
        (&get("@yarnpkg/cli-dist@3.6.4"), "$ yarn install --immutable")
    );
    let without = said(PackageManager::Yarn, Some("4.19.0"), &[]);
    assert_eq!(without[3], "$ yarn install --no-immutable");
}

#[test]
fn an_own_command_ends_at_its_first_error_and_never_looks_like_a_missing_manager() {
    let (command, _) = script(3, |_| {});
    let lock = [("package-lock.json", "{}")];
    let run = |own: &str| shell(&command, &lock, own);
    assert_eq!(
        run("npm ci --ignore-scripts\nnpm rebuild"),
        (
            0,
            [
                "npm 1.2.3",
                "npm ci --ignore-scripts cache=none",
                "npm rebuild cache=none"
            ]
            .map(String::from)
            .to_vec()
        )
    );
    let (code, said) = run("false\necho never");
    assert_eq!((code, said.len()), (1, 1), "{said:?}");
    assert_eq!(run("exit 90").0, 1);
    // Nobody called it with arguments.
    assert_eq!(run("echo \"$# [$*]\"").1.last().unwrap(), "0 []");
    let (command, _) = script(3, |frontend| frontend.manager_version = Some("99.0.0".into()));
    let (code, said) = shell(&command, &lock, "");
    assert_eq!((code, said.last().unwrap().as_str()), (90, "no such version"));
}

#[test]
fn the_build_script_gets_each_value_as_it_is() {
    let (command, input) = script(4, |frontend| {
        frontend.build = Some("printf '%s|' \"$VITE_ONE\" \"$VITE_TWO\"\nfalse\necho never".into());
        frontend.values = [("VITE_ONE", "a b\n$(echo c) \"d\" ü"), ("VITE_TWO", "")]
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .into();
    });
    let (code, said) = shell(&command, &[], &input);
    assert_eq!((code, said.join("\n").as_str()), (1, "a b\n$(echo c) \"d\" ü||"));
    let (command, input) = script(4, |frontend| frontend.manager = PackageManager::Pnpm);
    assert_eq!(
        shell(&command, &[], &input),
        (0, vec!["pnpm run build cache=none".to_owned()])
    );
}
