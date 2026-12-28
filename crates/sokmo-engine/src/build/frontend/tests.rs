use super::*;
use crate::build::{BuildReport, BuildWork};
use crate::job::{JobLimits, JobRequest, JobWork, start};

const ALL: [PackageManager; 4] = [
    PackageManager::Npm,
    PackageManager::Pnpm,
    PackageManager::Yarn,
    PackageManager::Bun,
];

fn frontend() -> Frontend {
    Frontend {
        node: "26".into(),
        node_from: None,
        manager: PackageManager::Npm,
        manager_version: None,
        install: None,
        build: None,
        values: BTreeMap::new(),
    }
}

fn work(frontend: Option<Frontend>) -> BuildWork {
    BuildWork {
        site: 7,
        owner: "owner-1".into(),
        code: "https://codeload.example.com/acme/shop".into(),
        sign_in: None,
        install: None,
        used_mib: None,
        frontend,
        fresh: false,
    }
}

fn request(frontend: Frontend) -> JobRequest {
    JobRequest {
        id: "019b4d3c-7a00-7c3e-9b1a-0123456789ab".into(),
        work: JobWork::Build(work(Some(frontend))),
        limits: JobLimits {
            memory_mib: FRONTEND_MEMORY,
            ..JobLimits::BUILD
        },
    }
}

#[test]
fn a_build_without_a_frontend_reads_as_before_for_an_older_agent() {
    assert_eq!(
        serde_json::to_string(&work(None)).unwrap(),
        r#"{"site":7,"owner":"owner-1","code":"https://codeload.example.com/acme/shop"}"#
    );
    let old: BuildWork = serde_json::from_str(&serde_json::to_string(&work(None)).unwrap()).unwrap();
    assert!(old.frontend.is_none());
}

#[test]
fn a_frontend_says_only_what_somebody_chose() {
    assert_eq!(
        serde_json::to_string(&frontend()).unwrap(),
        r#"{"node":"26","manager":"npm"}"#
    );
    let all = Frontend {
        node: "24".into(),
        node_from: Some("24.11.1".into()),
        manager: PackageManager::Pnpm,
        manager_version: Some("10.4.1".into()),
        install: Some("pnpm install --ignore-scripts".into()),
        build: Some("pnpm run build:ssr".into()),
        values: [("VITE_NAME".to_owned(), "Kedai \"Kopi\"\nTwo".to_owned())].into(),
    };
    let text = serde_json::to_string(&all).unwrap();
    assert!(serde_json::from_str::<Frontend>(&text).unwrap() == all, "{text}");
    assert!(serde_json::from_str::<Frontend>(r#"{"node":"26","manager":"npm","root":"web"}"#).is_err());
    assert!(serde_json::from_str::<Frontend>(r#"{"node":"26","manager":"deno"}"#).is_err());
}

#[test]
fn its_secrets_travel_on_stdin_and_a_wrong_part_never_leaves() {
    let good = |edit: fn(&mut Frontend)| {
        let mut frontend = frontend();
        edit(&mut frontend);
        start(&request(frontend))
    };
    let command = good(|frontend| {
        frontend.build = Some("npm run build -- --key=planted".into());
        frontend.values.insert("VITE_KEY".into(), "planted".into());
    })
    .unwrap();
    assert!(!command.script.contains("planted") && !command.display.contains("planted"));

    for wrong in [
        (|frontend| frontend.node = "latest".into()) as fn(&mut Frontend),
        |frontend| frontend.node = "24.x".into(),
        |frontend| frontend.node = "../24.1.1".into(),
        |frontend| frontend.node_from = Some("26".into()),
        |frontend| frontend.node_from = Some("24.11.1".into()),
        |frontend| frontend.node_from = Some("26.1.0 --x".into()),
        |frontend| (frontend.node, frontend.node_from) = ("26.1.0".into(), Some("26.1.0".into())),
        |frontend| frontend.manager_version = Some("latest".into()),
        |frontend| frontend.manager_version = Some("11.6.0 --registry=x".into()),
        |frontend| frontend.install = Some(" ".into()),
        |frontend| frontend.build = Some("npm run build\0".into()),
        |frontend| drop(frontend.values.insert("APP_KEY".into(), "x".into())),
        |frontend| drop(frontend.values.insert("VITE_A".into(), "a\0b".into())),
    ] {
        assert!(good(wrong).is_err());
    }
}

#[test]
fn only_names_for_visitors_go_into_the_frontend() {
    for name in ["VITE_APP_NAME", "VITE_x1", "VITE__"] {
        assert!(is_value_name(name), "{name}");
    }
    for name in [
        "",
        "VITE_",
        "APP_KEY",
        "vite_name",
        "MY_VITE_NAME",
        "VITE_A=B",
        "VITE_A B",
        "VITE_A\n",
        "VITE_É",
    ] {
        assert!(!is_value_name(name), "{name}");
    }
    let values = |count: usize, size: usize| -> BTreeMap<String, String> {
        (0..count).map(|n| (format!("VITE_{n:03}"), "x".repeat(size))).collect()
    };
    assert!(are_values(&values(MAX_VALUES, 100)) && !are_values(&values(MAX_VALUES + 1, 1)));
    assert!(are_values(&values(1, MAX_VALUES_SIZE - 8)) && !are_values(&values(1, MAX_VALUES_SIZE - 7)));
}

#[test]
fn versions_are_numbers_and_no_part_of_a_path() {
    for good in ["26", "8", "24.11.1", "0.10.0"] {
        assert!(is_node_choice(good), "{good}");
    }
    for wrong in [
        "",
        "v26",
        "24.11",
        "024",
        "24.11.1.1",
        "24.11.1-rc.1",
        "^24",
        "2600",
        "24/1",
        "24.. 1",
    ] {
        assert!(!is_node_choice(wrong), "{wrong}");
    }
    for good in ["11.6.0", "1.22.22", "12.0.0-rc.1"] {
        assert!(is_manager_version(good), "{good}");
    }
    for wrong in [
        "",
        "11",
        "11.6",
        "^11.6.0",
        "11.6.0+sha512.ab",
        "11.6.0-",
        "11.6.0 x",
        "latest",
        "1.2.3/4",
    ] {
        assert!(!is_manager_version(wrong), "{wrong}");
    }
}

#[test]
fn each_manager_has_its_commands() {
    let commands = |manager: PackageManager, version| {
        [
            manager.install(version, true),
            manager.install(version, false),
            manager.build(),
        ]
    };
    assert_eq!(
        commands(PackageManager::Npm, None),
        ["npm ci", "npm install", "npm run build"]
    );
    assert_eq!(
        commands(PackageManager::Pnpm, None),
        [
            "pnpm install --frozen-lockfile",
            "pnpm install --no-frozen-lockfile",
            "pnpm run build"
        ]
    );
    for old in [None, Some("1.22.22")] {
        assert_eq!(
            commands(PackageManager::Yarn, old),
            ["yarn install --frozen-lockfile", "yarn install", "yarn run build"]
        );
    }
    for new in ["2.4.3", "4.19.0", "10.0.0"] {
        assert_eq!(
            commands(PackageManager::Yarn, Some(new)),
            [
                "yarn install --immutable",
                "yarn install --no-immutable",
                "yarn run build"
            ]
        );
    }
    assert_eq!(
        commands(PackageManager::Bun, None),
        ["bun install --frozen-lockfile", "bun install", "bun run build"]
    );
}

#[test]
fn the_registry_has_each_manager_in_the_version_that_the_repository_asks_for() {
    let package = |manager: PackageManager, version| manager.package(version);
    assert_eq!(package(PackageManager::Npm, None), None);
    for (manager, version, wanted) in [
        (PackageManager::Npm, Some("11.6.0"), "npm@11.6.0"),
        (PackageManager::Pnpm, None, "pnpm@12"),
        (PackageManager::Pnpm, Some("10.4.1"), "pnpm@10.4.1"),
        (PackageManager::Yarn, None, "yarn@1"),
        (PackageManager::Yarn, Some("1.22.22"), "yarn@1.22.22"),
        (PackageManager::Yarn, Some("4.19.0"), "@yarnpkg/cli-dist@4.19.0"),
        (PackageManager::Bun, None, "bun@1"),
    ] {
        assert_eq!(package(manager, version).as_deref(), Some(wanted));
    }
}

#[test]
fn a_lock_file_that_does_not_fit_is_the_one_that_is_there_or_none() {
    let message = |file: Option<&str>| {
        let report = BuildReport {
            lock_file: file.map(String::from),
            ..BuildReport::default()
        };
        assert_eq!(
            report.message(JobProblem::DiskSpace),
            JobProblem::DiskSpace.message_for_build()
        );
        assert_eq!(report.has_no_lock_file(), file == Some(""));
        report.message(JobProblem::FrontendLockMismatch)
    };
    let files = ALL.map(PackageManager::lock_files).concat();
    for manager in ALL {
        for file in manager.lock_files() {
            let message = message(Some(file));
            assert!(message.starts_with(&format!("{file} does not fit")), "{message}");
            assert!(message.contains(&format!("un {} install", manager.name())), "{message}");
        }
    }
    // An own command, no lock file, and one that this version does not know.
    for unknown in [None, Some(""), Some("other.lock")] {
        let message = message(unknown);
        assert!(!files.iter().any(|file| message.contains(file)), "{message}");
    }
}

#[test]
fn a_report_without_a_frontend_says_nothing_about_a_lock_file() {
    let text = serde_json::to_string(&BuildReport::default()).unwrap();
    assert!(!text.contains("lock"), "{text}");
    assert!(!BuildReport::default().has_no_lock_file());
}
