use std::collections::BTreeMap;

use sokmo_engine::php::PhpVersion;

use super::*;

fn app(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

fn frontend() -> Frontend {
    Frontend {
        node: "24".into(),
        node_from: None,
        manager: PackageManager::Npm,
        manager_version: None,
        install: None,
        build: None,
        values: BTreeMap::new(),
    }
}

/// A lock file with this package beside a good one.
fn lock(place: &str, package: &str) -> String {
    format!(
        r#"{{"lockfileVersion":3,"packages":{{"":{{"name":"shop"}},
        "node_modules/vite":{{"resolved":"https://registry.npmjs.org/vite.tgz","integrity":"sha512-x"}},
        "{place}":{package}}}}}"#
    )
}

fn npm_of(files: &[(&str, &str)]) -> Result<Vec<String>, Packages> {
    npm(app(files).path(), &frontend(), "24.24.0").map(|npm| npm.scripts)
}

/// So many packages in each other.
fn deep(times: usize) -> &'static str {
    vec!["node_modules"; times].join("/").leak()
}

const GOOD: &str = r#""resolved":"https://registry.npmjs.org/x.tgz","integrity":"sha512-x""#;

#[test]
fn only_a_lock_file_that_says_all_about_every_package_is_enough() {
    use Packages::{OwnFiles, Unclear};
    let good = |more: &str| format!("{{{GOOD}{more}}}");
    let script = |more: &str| good(&format!(r#","hasInstallScript":true{more}"#));
    let here = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    type Case = (&'static str, String, Result<&'static [&'static str], Packages>);
    let cases: Vec<Case> = vec![
        ("node_modules/x", good(""), Ok(&[])),
        ("node_modules/x", script(""), Ok(&["x"])),
        ("node_modules/@acme/x", script(""), Ok(&["@acme/x"])),
        ("node_modules/vite/node_modules/x", script(""), Ok(&["x"])),
        // Not for this server, so npm leaves it out.
        ("node_modules/x", script(r#","optional":true,"os":["darwin"]"#), Ok(&[])),
        ("node_modules/x", script(r#","optional":true,"os":["!linux"]"#), Ok(&[])),
        ("node_modules/x", script(r#","optional":true,"cpu":["mips"]"#), Ok(&[])),
        (
            "node_modules/x",
            script(&format!(r#","os":["!win32"],"cpu":["{here}"]"#)),
            Ok(&["x"]),
        ),
        // npm removes it when its script fails, and only while it installs.
        ("node_modules/x", script(r#","optional":true"#), Err(Unclear)),
        ("node_modules/x", script(r#","inBundle":true"#), Err(Unclear)),
        ("node_modules/x", r#"{"inBundle":true}"#.into(), Ok(&[])),
        // Code of the app itself.
        (
            "node_modules/x",
            r#"{"resolved":"packages/x","link":true}"#.into(),
            Err(OwnFiles),
        ),
        ("packages/x", r#"{"version":"1.0.0"}"#.into(), Err(OwnFiles)),
        ("../x", r#"{"version":"1.0.0"}"#.into(), Err(OwnFiles)),
        (
            "node_modules/x",
            r#"{"resolved":"file:x.tgz","integrity":"sha512-x"}"#.into(),
            Err(OwnFiles),
        ),
        (
            "node_modules/x",
            good(r#","patched":{"path":"patches/x.patch"}"#),
            Err(OwnFiles),
        ),
        ("node_modules/x", good(r#","npmExtensionApplied":true"#), Err(OwnFiles)),
        // What the address gives can be something else tomorrow.
        (
            "node_modules/x",
            r#"{"resolved":"https://example.com/x.tgz"}"#.into(),
            Err(Unclear),
        ),
        ("node_modules/x", r#"{"version":"1.0.0"}"#.into(), Err(Unclear)),
        (
            "node_modules/x",
            r#"{"resolved":"git+ssh://git@example.com/x.git#1f2e","integrity":"x"}"#.into(),
            Err(Unclear),
        ),
        (
            "node_modules/x",
            r#"{"resolved":"https://example.com/x.tgz","integrity":""}"#.into(),
            Err(Unclear),
        ),
        (
            "node_modules/x",
            r#"{"resolved":"https://example.com/x.tgz","integrity":"md5-x"}"#.into(),
            Err(Unclear),
        ),
        ("node_modules/x", r#"{"integrity":"sha1-x"}"#.into(), Ok(&[])),
        // A name becomes an argument.
        ("node_modules/--ignore-scripts=false", script(""), Err(Unclear)),
        ("node_modules/x y", script(""), Err(Unclear)),
        ("node_modules/$(id)", script(""), Err(Unclear)),
        ("node_modules/../../x", script(""), Err(Unclear)),
        ("node_modules/@acme", script(""), Err(Unclear)),
        ("node_modules/", script(""), Err(Unclear)),
        ("node_modules/../../x", good(""), Err(Unclear)),
        // As long as no real one, and each search in it takes longer.
        (deep(77), good(""), Ok(&[])),
        (deep(78), good(""), Err(Unclear)),
        // Not what it should be.
        ("node_modules/x", "7".into(), Err(Unclear)),
        ("node_modules/x", good(r#","os":"linux""#), Err(Unclear)),
        ("node_modules/x", good(r#","hasInstallScript":"no""#), Err(Unclear)),
        ("node_modules/x", good(r#","integrity":"sha512-y""#), Err(Unclear)),
    ];
    for (place, package, expected) in cases {
        let found = npm_of(&[("package.json", "{}"), ("package-lock.json", &lock(place, &package))]);
        let expected = expected.map(|names| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>());
        assert_eq!(found, expected, "{place} {package}");
    }
}

/// As the kits have it: the package for WebAssembly brings others, and none of them is for a server.
#[test]
fn only_packages_that_belong_on_this_server_have_to_be_there() {
    let cpu = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let expected = |packages: serde_json::Value| {
        let mut all = serde_json::json!({ "": {
            "dependencies": { "vite": "8" }, "devDependencies": { "oxide": "4" }, "optionalDependencies": { "sharp": "1" }
        } });
        for (place, about) in packages.as_object().unwrap() {
            all[place] = about.clone();
        }
        let lock = serde_json::json!({ "lockfileVersion": 3, "packages": all }).to_string();
        parse::<PackageLock>(lock.as_bytes()).unwrap().expected().unwrap()
    };
    let there = expected(serde_json::json!({
        "node_modules/vite": { "dependencies": { "a": "1", "b": "1" }, "peerDependencies": { "peer": "1", "absent": "1" } },
        "node_modules/a": { "dependencies": { "b": "2", "vite": "8" } },
        "node_modules/a/node_modules/b": { "dependencies": { "c": "1" } },
        "node_modules/b": {},
        "node_modules/c": {},
        "node_modules/peer": { "os": ["!win32"] },
        "node_modules/oxide": { "optionalDependencies": { "gnu": "4", "musl": "4", "wasm": "4", "mac": "4" } },
        "node_modules/gnu": { "optional": true, "os": ["linux"], "cpu": [cpu], "libc": ["glibc"] },
        "node_modules/musl": { "optional": true, "os": ["linux"], "cpu": [cpu], "libc": ["musl"] },
        "node_modules/mac": { "optional": true, "os": ["darwin"] },
        "node_modules/wasm": { "optional": true, "cpu": ["wasm32"], "dependencies": { "core": "1", "runtime": "1" } },
        "node_modules/wasm/node_modules/core": { "optional": true, "inBundle": true },
        "node_modules/runtime": { "optional": true, "dependencies": { "core": "1" } },
        "node_modules/core": { "optional": true },
        "node_modules/sharp": { "optional": true },
    }));
    let names = [
        "a",
        "a/node_modules/b",
        "b",
        "c",
        "gnu",
        "oxide",
        "peer",
        "sharp",
        "vite",
    ];
    let mut names = names.map(|name| format!("node_modules/{name}"));
    names.sort();
    assert_eq!(there, names);

    let dir = tempfile::tempdir().unwrap();
    for name in &there {
        assert!(lock::missing(dir.path(), &there).unwrap().is_some(), "{name}");
        fs::create_dir_all(dir.path().join(name)).unwrap();
        fs::write(dir.path().join(name).join("package.json"), "").unwrap();
    }
    assert_eq!(lock::missing(dir.path(), &there).unwrap(), None);

    // Without the app in it, nobody knows where to begin.
    let lock = r#"{"lockfileVersion":3,"packages":{}}"#;
    let found = npm_of(&[("package.json", "{}"), ("package-lock.json", lock)]);
    assert_eq!(found, Err(Packages::Unclear));
}

#[test]
fn settings_that_nobody_looked_at_keep_nothing() {
    let good = lock("node_modules/x", &format!("{{{GOOD}}}"));
    for (settings, is_known) in [
        ("", true),
        ("ignore-scripts=true\n", true),
        ("; a note\n# another\n\n  audit = false \r\nfund=false", true),
        (
            "@acme:registry=https://npm.example.com/\n//npm.example.com/:_authToken=${TOKEN}",
            true,
        ),
        ("legacy-peer-deps", true),
        // Packages for another computer.
        ("cpu=arm64", false),
        ("audit=false\nos=darwin", false),
        ("libc = musl", false),
        ("audit=false\rcpu=arm64", false),
        ("\"cpu\"=arm64", false),
        ("cpu[]=arm64", false),
        // Fewer packages, or in other places.
        ("omit=dev", false),
        ("include[]=optional", false),
        ("install-strategy=linked", false),
        ("extension-file=own.mjs", false),
        ("[cpu]", false),
        ("a-later-setting=1", false),
        ("@acme:cpu=arm64", false),
    ] {
        let found = npm_of(&[
            ("package.json", "{}"),
            ("package-lock.json", &good),
            (".npmrc", settings),
        ]);
        assert_eq!(
            found.map(drop),
            if is_known { Ok(()) } else { Err(Packages::Unclear) },
            "{settings:?}"
        );
    }
}

#[test]
fn a_file_that_cannot_be_looked_at_is_not_one_that_is_absent() {
    let dir = app(&[("file", "")]);
    assert!(read_all(dir.path(), &[".npmrc"]).unwrap().is_empty());
    assert_eq!(read_all(&dir.path().join("file"), &[".npmrc"]), Err(Packages::Unclear));
}

#[test]
fn an_app_whose_own_code_has_a_part_in_the_install_keeps_nothing() {
    use Packages::{NoLockFile, OwnFiles, Scripts, Unclear};
    let good = lock("node_modules/x", &format!(r#"{{{GOOD},"hasInstallScript":true}}"#));
    let good = good.as_str();
    let deep = "[".repeat(100_000);
    type Case<'a> = (Vec<(&'a str, &'a str)>, Result<usize, Packages>);
    let cases: Vec<Case<'_>> = vec![
        (vec![("package.json", "{}"), ("package-lock.json", good)], Ok(1)),
        (vec![("package.json", "{}"), ("npm-shrinkwrap.json", good)], Ok(1)),
        (
            vec![
                ("package.json", "{}"),
                ("package-lock.json", good),
                ("npm-shrinkwrap.json", good),
            ],
            Err(Unclear),
        ),
        (vec![("package.json", "{}")], Err(NoLockFile)),
        (vec![("package-lock.json", good)], Err(Unclear)),
        (
            vec![
                ("package.json", r#"{"workspaces":["packages/*"]}"#),
                ("package-lock.json", good),
            ],
            Err(OwnFiles),
        ),
        (
            vec![
                ("package.json", r#"{"scripts":{"postinstall":"patch-package"}}"#),
                ("package-lock.json", good),
            ],
            Err(Scripts),
        ),
        (
            vec![
                ("package.json", r#"{"scripts":{"prepare":"husky"}}"#),
                ("package-lock.json", good),
            ],
            Err(Scripts),
        ),
        (
            vec![("package.json", "{}"), ("package-lock.json", good), ("binding.gyp", "")],
            Err(Scripts),
        ),
        // No script runs then, also not one of the app.
        (
            vec![
                ("package.json", r#"{"scripts":{"prepare":"husky"}}"#),
                ("package-lock.json", good),
                (".npmrc", "; settings\nignore-scripts = true\n"),
            ],
            Ok(0),
        ),
        (
            vec![
                ("package.json", r#"{"scripts":{"prepare":"husky"}}"#),
                ("package-lock.json", good),
                (".npmrc", "ignore-scripts=true\nignore-scripts=false"),
            ],
            Err(Scripts),
        ),
        // npm 12 changes packages with it, and compares it with the lock file.
        (
            vec![
                ("package.json", "{}"),
                ("package-lock.json", good),
                (".npm-extension.mjs", ""),
            ],
            Err(OwnFiles),
        ),
        (
            vec![
                ("package.json", "{}"),
                ("package-lock.json", good),
                (".npm-extension.cjs", ""),
            ],
            Err(OwnFiles),
        ),
        // Written in another way, npm reads it and not the agent.
        (
            vec![
                ("package.json", "{}"),
                ("package-lock.json", good),
                (".npmrc", "ignore-scripts=\"true\""),
            ],
            Ok(1),
        ),
        (
            vec![
                ("package.json", "{}"),
                ("package-lock.json", r#"{"lockfileVersion":1,"packages":{}}"#),
            ],
            Err(Unclear),
        ),
        (
            vec![
                ("package.json", "{}"),
                ("package-lock.json", r#"{"lockfileVersion":4,"packages":{}}"#),
            ],
            Err(Unclear),
        ),
        (vec![("package.json", "{}"), ("package-lock.json", "{}")], Err(Unclear)),
        (vec![("package.json", "{}"), ("package-lock.json", &deep)], Err(Unclear)),
        (vec![("package.json", "[]"), ("package-lock.json", good)], Err(Unclear)),
    ];
    for (files, expected) in cases {
        let names: Vec<_> = files
            .iter()
            .map(|(name, text)| (*name, &text[..text.len().min(80)]))
            .collect();
        assert_eq!(npm_of(&files).map(|scripts| scripts.len()), expected, "{names:?}");
    }
    let dir = app(&[("package.json", "{}"), ("package-lock.json", good)]);
    let why = |edit: fn(&mut Frontend)| {
        let mut frontend = frontend();
        edit(&mut frontend);
        npm(dir.path(), &frontend, "24.24.0").map(|_| ()).unwrap_err()
    };
    assert_eq!(
        why(|frontend| frontend.install = Some("npm ci".into())),
        Packages::OwnCommand
    );
    for manager in [PackageManager::Pnpm, PackageManager::Yarn, PackageManager::Bun] {
        let mut frontend = frontend();
        frontend.manager = manager;
        let why = npm(dir.path(), &frontend, "24.24.0").map(|_| ()).unwrap_err();
        assert_eq!(why, Packages::PackageManager);
    }
}

#[test]
fn only_an_npm_that_was_compared_works_in_two_parts() {
    let good = lock("node_modules/x", &format!("{{{GOOD}}}"));
    let dir = app(&[("package.json", "{}"), ("package-lock.json", &good)]);
    for (version, node, is_used) in [
        (None, "24.24.0", true),
        (None, "18.0.0", true),
        (None, "26.1.0", true),
        (None, "16.20.2", false),
        (None, "27.0.0", false),
        (Some("8.19.4"), "16.20.2", true),
        (Some("12.0.0"), "24.24.0", true),
        (Some("6.14.18"), "24.24.0", false),
        (Some("13.0.0"), "24.24.0", false),
    ] {
        let mut frontend = frontend();
        frontend.manager_version = version.map(String::from);
        let found = npm(dir.path(), &frontend, node).map(|_| ());
        let expected = if is_used { Ok(()) } else { Err(Packages::PackageManager) };
        assert_eq!(found, expected, "{version:?} {node}");
    }
}

/// The app is somebody else's, and this reads it as root.
#[test]
fn a_file_that_is_a_link_a_pipe_or_very_large_is_not_read() {
    let good = lock("node_modules/x", &format!("{{{GOOD}}}"));
    let made: [fn(&Path, &str); 4] = [
        |path, text| {
            let other = path.with_file_name("other");
            fs::write(&other, text).unwrap();
            std::os::unix::fs::symlink(other, path).unwrap();
        },
        |path, _| fs::create_dir(path).unwrap(),
        |path, _| {
            assert!(
                std::process::Command::new("mkfifo")
                    .arg(path)
                    .status()
                    .unwrap()
                    .success()
            );
        },
        |path, text| {
            fs::write(path, text).unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_len(LARGEST + 1)
                .unwrap();
        },
    ];
    for name in ["package.json", "package-lock.json", ".npmrc"] {
        for make in made {
            let dir = app(&[("package.json", "{}"), ("package-lock.json", &good)]);
            let path = dir.path().join(name);
            let _ = fs::remove_file(&path);
            make(&path, if name == "package-lock.json" { &good } else { "{}" });
            let why = npm(dir.path(), &frontend(), "24.24.0").map(|_| ()).unwrap_err();
            assert_eq!(why, Packages::Unclear, "{name}");
        }
    }
}

#[test]
fn two_apps_are_never_taken_for_the_same() {
    let sum_of = |files: &[(&'static str, &str)]| {
        let files: Vec<_> = files
            .iter()
            .map(|(name, text)| (*name, text.as_bytes().to_vec()))
            .collect();
        sum(&files)
    };
    let sums = [
        sum_of(&[("a", "one"), ("b", "two")]),
        sum_of(&[("a", "one\nb 3\ntwo")]),
        sum_of(&[("a", "oneb\ntwo")]),
        sum_of(&[("a", "onetwo"), ("b", "")]),
        sum_of(&[("a", "one")]),
        sum_of(&[("a", "one"), ("b", "")]),
        sum_of(&[("b", "one"), ("a", "two")]),
    ];
    let different: std::collections::BTreeSet<_> = sums.iter().collect();
    assert_eq!(different.len(), sums.len());
}

fn php_of(files: &[(&str, &str)]) -> Result<(), Packages> {
    let php = Php {
        version: PhpVersion::V8_5,
        extensions: None,
    };
    let composer = Composer {
        php: &php,
        version: "2.11.4",
        sign_in: None,
    };
    super::php(app(files).path(), &composer).map(|_| ())
}

#[test]
fn an_app_of_composer_keeps_its_packages_only_when_they_come_from_elsewhere() {
    use Packages::{NoLockFile, OwnFiles, Scripts, Unclear};
    let package = |dist: &str| format!(r#"{{"packages":[{{"name":"acme/x"{dist}}}],"packages-dev":[7]}}"#);
    let good = package(r#","dist":{"type":"zip","url":"https://api.example.com/x.zip"}"#);
    let good = good.as_str();
    let (path, archive, none) = (
        package(r#","dist":{"type":"path","url":"https://packages/x"}"#),
        package(r#","dist":{"type":"zip","url":"artifacts/x.zip"}"#),
        package(""),
    );
    let cases: Vec<(&str, &str, Result<(), Packages>)> = vec![
        ("{}", good, Ok(())),
        (
            r#"{"scripts":{"post-autoload-dump":["x"],"pre-package-uninstall":["x"]}}"#,
            good,
            Ok(()),
        ),
        (r#"{"config":{"optimize-autoloader":true}}"#, good, Ok(())),
        (
            r#"{"scripts":{"pre-install-cmd":"@php artisan down"}}"#,
            good,
            Err(Scripts),
        ),
        (r#"{"scripts":{"pre-autoload-dump":[]}}"#, good, Err(Scripts)),
        (r#"{"config":{"vendor-dir":"lib"}}"#, good, Err(Unclear)),
        ("{}", &path, Err(OwnFiles)),
        ("{}", &archive, Err(OwnFiles)),
        ("{}", &none, Err(Unclear)),
        ("{}", "{}", Err(Unclear)),
        ("no json", good, Err(Unclear)),
    ];
    for (about, lock, expected) in cases {
        let found = php_of(&[("composer.json", about), ("composer.lock", lock)]);
        assert_eq!(found, expected, "{about} {lock}");
    }
    assert_eq!(php_of(&[("composer.json", "{}")]), Err(NoLockFile));
    // The app has its packages in its own code.
    let own = [("composer.json", "{}"), ("composer.lock", good), ("vendor", "")];
    assert_eq!(php_of(&own), Err(OwnFiles));
}
