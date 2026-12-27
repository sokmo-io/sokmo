use std::collections::HashMap;

use super::*;
use crate::models::{AskedNode, NamedManager};

fn found(locks: &[&str]) -> FoundFrontend {
    FoundFrontend {
        builds: true,
        locks: locks.iter().map(|lock| (*lock).to_owned()).collect(),
        ..FoundFrontend::default()
    }
}

fn named(name: PackageManager, version: Option<&str>, file: &str) -> Option<NamedManager> {
    Some(NamedManager {
        name,
        version: version.map(str::to_owned),
        file: file.to_owned(),
    })
}

#[test]
fn without_a_word_in_the_code_it_is_npm_and_the_newest_long_term_version() {
    let (found, choice) = (found(&[]), FrontendChoice::default());
    let request = Plan::new(&found, &choice).request(BTreeMap::new());
    assert_eq!((request.node.as_str(), request.manager), ("26", PackageManager::Npm));
    assert_eq!(
        (request.manager_version, request.install, request.build),
        (None, None, None)
    );
    assert_eq!(
        Plan::new(&found, &choice).install_with(PackageManager::Npm),
        "npm install"
    );
}

#[test]
fn a_lock_file_gives_the_command_that_keeps_to_it() {
    let choice = FrontendChoice::default();
    let mut found = found(&["package-lock.json", "bun.lockb"]);
    let with = |found: &FoundFrontend, manager| Plan::new(found, &choice).install_with(manager);
    assert_eq!(with(&found, PackageManager::Npm), "npm ci");
    assert_eq!(with(&found, PackageManager::Bun), "bun install --frozen-lockfile");
    // Only its own lock file counts.
    assert_eq!(with(&found, PackageManager::Pnpm), "pnpm install --no-frozen-lockfile");
    // The two generations of Yarn have other options, and nobody knows yet which one it is.
    found.locks = vec!["yarn.lock".to_owned()];
    assert_eq!(with(&found, PackageManager::Yarn), "yarn install");
    found.manager = named(PackageManager::Yarn, Some("4.5.0"), "package.json");
    assert_eq!(with(&found, PackageManager::Yarn), "yarn install --immutable");
}

#[test]
fn a_choice_wins_over_the_code() {
    let mut found = found(&["pnpm-lock.yaml"]);
    found.manager = named(PackageManager::Pnpm, Some("10.4.1"), "package.json");
    found.node = Some(AskedNode {
        text: ">=20 <23".to_owned(),
        file: "package.json".to_owned(),
    });
    let nothing = FrontendChoice::default();
    let request = Plan::new(&found, &nothing).request(BTreeMap::new());
    assert_eq!((request.node.as_str(), request.manager), ("22", PackageManager::Pnpm));
    assert_eq!(request.manager_version.as_deref(), Some("10.4.1"));

    let choice = FrontendChoice {
        node: Some("24".to_owned()),
        manager: Some(PackageManager::Npm),
        install: Some("npm install --legacy-peer-deps".to_owned()),
        build: None,
    };
    let request = Plan::new(&found, &choice).request(BTreeMap::new());
    assert_eq!((request.node.as_str(), request.manager), ("24", PackageManager::Npm));
    assert_eq!(request.install.as_deref(), Some("npm install --legacy-peer-deps"));
    // The version in the code is one of pnpm.
    assert_eq!(request.manager_version, None);
}

#[test]
fn the_two_steps_stand_between_the_app_and_the_packing() {
    let keys = |frontend| steps(frontend).into_iter().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(
        keys(false),
        ["build_code", "build_packages", "build_prepare", "build_pack"]
    );
    assert_eq!(
        keys(true),
        [
            "build_code",
            "build_packages",
            "build_prepare",
            "build_node",
            "build_frontend",
            "build_pack"
        ]
    );
}

#[test]
fn a_secret_stays_out_and_the_log_says_only_its_name() {
    let known: HashMap<String, String> = [
        ("VITE_APP_NAME", "Shop"),
        ("VITE_API_TOKEN", "not-for-visitors"),
        ("DB_PASSWORD", "hidden"),
        ("NODE_OPTIONS", "--require=/tmp/x.js"),
    ]
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .into();
    let values = BrowserValues::of(&known, &["VITE_APP_NAME".to_owned()]);
    assert_eq!(
        values.given.into_iter().collect::<Vec<_>>(),
        [("VITE_APP_NAME".to_owned(), "Shop".to_owned())]
    );
    assert_eq!(values.secret, ["VITE_API_TOKEN"]);
}

#[test]
fn a_build_gets_no_more_values_than_the_server_takes() {
    let names: Vec<String> = (0..MAX_VALUES + 3).map(|at| format!("VITE_KEY_{at:03}")).collect();
    let known = names.iter().map(|name| (name.clone(), "1".to_owned())).collect();
    let values = BrowserValues::of(&known, &names);
    assert_eq!((values.given.len(), values.beyond.len()), (MAX_VALUES, 3));
    assert!(sokmo_engine::build::frontend::are_values(&values.given));

    let known = [("VITE_BIG".to_owned(), "x".repeat(MAX_VALUES_SIZE))].into();
    let values = BrowserValues::of(&known, &["VITE_BIG".to_owned()]);
    assert!(values.given.is_empty());
    assert!(
        values
            .left_out()
            .is_some_and(|text| text.contains("VITE_BIG") && !text.contains("xxx"))
    );
}
