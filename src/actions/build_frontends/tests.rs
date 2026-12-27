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
fn the_log_says_when_the_version_is_not_plainly_the_one_in_the_code() {
    let mut found = found(&[]);
    let mut about = |text: &str, choice: Option<&str>| {
        found.node = Some(AskedNode {
            text: text.to_owned(),
            file: ".nvmrc".to_owned(),
        });
        let choice = FrontendChoice {
            node: choice.map(str::to_owned),
            ..FrontendChoice::default()
        };
        let plan = Plan::new(&found, &choice);
        let request = plan.request(BTreeMap::new());
        (request.node, request.node_from, plan.about_node(), plan.no_such_node())
    };
    for plain in ["24", "v24.11.1", ">=22", "lts/*"] {
        assert_eq!(about(plain, None).2, None, "{plain}");
    }
    let (node, from, said, unmet) = about("~24.11", None);
    assert_eq!((node.as_str(), from, unmet), ("24.11.0", None, false));
    assert!(said.unwrap().contains(".nvmrc") && !about("~24.11", None).2.unwrap().contains("~24.11"));

    // The words of a stranger are not in the log.
    let (node, _, said, unmet) = about("24\n$(id)", None);
    assert_eq!((node.as_str(), unmet), ("26", true));
    let said = said.unwrap();
    assert!(said.contains("found no version") && !said.contains("id)"), "{said}");

    // An older release of the version, kept on the server, does not do.
    let (node, from, said, _) = about("^24.11", None);
    assert_eq!((node.as_str(), from.as_deref(), said), ("24", Some("24.11.0"), None));
    let (node, from, said, _) = about("^24.11", Some("22"));
    assert_eq!((node.as_str(), from, said), ("22", None, None));
}
