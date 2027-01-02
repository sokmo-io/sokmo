use std::sync::Mutex;

use sokmo_engine::php::{PhpState, PhpVersion};

use super::php::Reason;
use super::*;

const TODAY: Day = (2026, 12, 23);

fn files(texts: &[(&str, &str)]) -> Files {
    let mut files = Files::default();
    for (path, text) in texts {
        let top = path
            .split_once('/')
            .map_or_else(|| (*path).to_owned(), |(folder, _)| format!("{folder}/"));
        files.names.insert(top);
        files.texts.insert((*path).to_owned(), (*text).to_owned());
    }
    files
}

fn seen(texts: &[(&str, &str)]) -> Project {
    recognise(&files(texts), TODAY)
}

fn runs(project: &Project) -> Vec<(Feature, Certainty, &str)> {
    let list = project.running.iter();
    list.map(|running| (running.feature, running.certainty, running.file.as_str()))
        .collect()
}

const COMPOSER_JSON: &str = r#"{
    "name": "acme/shop",
    "type": "project",
    "require": {
        "php": "^8.3",
        "ext-gd": "*",
        "inertiajs/inertia-laravel": "^3.0",
        "laravel/framework": "^13.0",
        "laravel/horizon": "^5.40",
        "laravel/tinker": "^3.0"
    },
    "require-dev": { "laravel/pint": "^1.24", "laravel/reverb": "^1.0" }
}"#;

const COMPOSER_LOCKED: &str = r#"{
    "content-hash": "0d1f",
    "packages": [
        { "name": "brick/math", "version": "0.14.1", "require": { "php": "^8.2" } },
        { "name": "laravel/framework", "version": "v13.4.1",
          "require": { "php": "^8.3", "ext-ctype": "*", "ext-mbstring": "*", "ext-session": "*" } }
    ],
    "packages-dev": [ { "name": "acme/old-tool", "version": "1.0", "require": { "php": "<8.4" } } ],
    "platform": { "php": "^8.3" }
}"#;

const PACKAGE_JSON: &str = r#"{
    "private": true,
    "dependencies": { "@inertiajs/react": "^3.11.0", "react": "^19.3.0" },
    "devDependencies": { "vite": "^8.0.0" }
}"#;

const CARGO_TOML: &str = r#"
[package]
name = "shop"
version = "0.1.0"

[dependencies]
laravel-rust = { version = "0.4", features = ["database-postgres", "redis", "reverb"] }
"#;

const GO_MOD: &str = "module app

go 1.27.0

toolchain go1.27.1

require (
\tgithub.com/stripe/stripe-go/v84 v84.1.0
\tgo.laravel.com v0.5.0
)

require (
\tgithub.com/jackc/pgx/v5 v5.8.0 // indirect
)
";

#[test]
fn a_laravel_app_in_php() {
    let project = seen(&[
        ("composer.json", COMPOSER_JSON),
        ("composer.lock", COMPOSER_LOCKED),
        ("package.json", PACKAGE_JSON),
        ("package-lock.json", ""),
        (".nvmrc", "v24.21.0\n"),
        (
            "routes/console.php",
            "<?php\nuse Illuminate\\Support\\Facades\\Schedule;\n\nSchedule::command('orders:close')->hourly();\n",
        ),
    ]);
    assert_eq!(project.kind, Answer::found(Kind::LaravelPhp, "composer.json"));
    assert_eq!(project.laravel, Answer::found("13.4.1".into(), "composer.lock"));
    let react = Frontend {
        pages: Pages::Inertia,
        library: Some(Library::React),
    };
    assert_eq!(project.frontend, Answer::found(react, "composer.json"));
    assert_eq!(
        project.package_manager,
        Answer::found(PackageManager::Npm, "package-lock.json")
    );
    assert_eq!(project.node, Answer::found("24.21.0".into(), ".nvmrc"));
    // Reverb is a tool for development here, and Horizon runs the queue.
    assert_eq!(
        runs(&project),
        [
            (Feature::Horizon, Certainty::Found, "composer.json"),
            (Feature::Scheduler, Certainty::Found, "routes/console.php"),
        ]
    );
    assert!(project.running.iter().all(|one| one.supported));
    let php = project.php.unwrap();
    assert_eq!(php.asked, Answer::found("^8.3".into(), "composer.json"));
    assert_eq!((php.suggested, php.reason), (Some(PhpVersion::V8_5), Reason::Newest));
    assert!(php.missing_extensions.is_empty());
    let states: Vec<_> = php
        .choices
        .iter()
        .map(|choice| (choice.state, choice.allowed))
        .collect();
    assert_eq!(
        states,
        [
            (PhpState::New, true),
            (PhpState::Suggested, true),
            (PhpState::Supported, true),
            (PhpState::SecurityOnly, true)
        ]
    );
}

/// The suggestion for an app that asks for `php`, with one locked package that asks for `package`.
fn suggestion(php: &str, package: &str) -> (Option<&'static str>, Reason, Option<String>) {
    let composer = format!(r#"{{"require":{{"laravel/framework":"^13.0"{php}}}}}"#);
    let lock = format!(r#"{{"packages":[{{"name":"acme/pdf","version":"2.0.0","require":{{{package}}}}}]}}"#);
    let php = seen(&[("composer.json", &composer), ("composer.lock", &lock)])
        .php
        .unwrap();
    (php.suggested.map(PhpVersion::as_str), php.reason, php.package)
}

#[test]
fn one_php_version_is_suggested_with_a_reason() {
    for (php, package, suggested, reason) in [
        (r#","php":"^8.2""#, "", Some("8.5"), Reason::Newest),
        (r#","php":">=8.2 <8.5""#, "", Some("8.4"), Reason::App),
        (r#","php":"~8.3.0""#, r#""php":"<8.5""#, Some("8.3"), Reason::App),
        (
            r#","php":"^8.3""#,
            r#""php":"~8.3.0 || ~8.4.0""#,
            Some("8.4"),
            Reason::Package,
        ),
        (r#","php":"^8.6""#, "", Some("8.6"), Reason::Only),
        (r#","php":"^7.4""#, "", None, Reason::App),
        (r#","php":"^8.3""#, r#""php":"^7.4""#, None, Reason::Package),
        ("", "", Some("8.5"), Reason::Unknown),
        (r#","php":"whatever""#, "", Some("8.5"), Reason::Unknown),
        (r#","php":["8.4"]"#, "", Some("8.5"), Reason::Unknown),
    ] {
        let package_name = (reason == Reason::Package).then(|| "acme/pdf".to_owned());
        assert_eq!(
            suggestion(php, package),
            (suggested, reason, package_name),
            "{php} {package}"
        );
    }
}

#[test]
fn the_platform_of_composer_json_decides_the_php_version() {
    for (require, pin, suggested, reason, allowed) in [
        (
            "^8.2",
            r#""8.4.12""#,
            "8.4",
            Reason::Platform,
            [true, true, true, false],
        ),
        ("^8.2", r#""8.5""#, "8.5", Reason::Platform, [true, true, false, false]),
        // Sokmo has no such version, so it goes by the packages.
        ("^8.2", r#""8.2.0""#, "8.5", Reason::Newest, [true; 4]),
        ("^8.2", "false", "8.5", Reason::Newest, [true; 4]),
        // The app refuses its own platform.
        ("<8.4", r#""8.4""#, "", Reason::App, [false; 4]),
    ] {
        let composer = format!(
            r#"{{"require":{{"laravel/framework":"^13.0","php":"{require}"}},"config":{{"platform":{{"php":{pin}}}}}}}"#
        );
        let php = seen(&[("composer.json", &composer)]).php.unwrap();
        assert_eq!(
            php.suggested.map_or("", PhpVersion::as_str),
            suggested,
            "{require} {pin}"
        );
        assert_eq!(php.reason, reason, "{require} {pin}");
        let choices: Vec<_> = php.choices.iter().map(|choice| choice.allowed).collect();
        assert_eq!(choices, allowed, "{require} {pin}");
    }
}

#[test]
fn a_blocked_php_version_names_what_blocks_it() {
    let blocked = |php: &str, name: &str| {
        let composer = format!(r#"{{"require":{{"laravel/framework":"^13.0","php":"{php}"}}}}"#);
        let lock = format!(r#"{{"packages":[{{"name":"{name}","require":{{"php":"<8.5"}}}}]}}"#);
        let files = files(&[("composer.json", &composer), ("composer.lock", &lock)]);
        let choices = recognise(&files, (2026, 12, 23)).php.unwrap().choices;
        let said = choices.into_iter().map(|choice| (choice.allowed, choice.blocked_by));
        said.collect::<Vec<_>>()
    };
    let pdf = || Some("acme/pdf".to_owned());
    let rest = [(true, None), (true, None)];
    assert_eq!(blocked("^8.3", "acme/pdf")[..2], [(false, pdf()), (false, pdf())]);
    assert_eq!(blocked("^8.3", "acme/pdf")[2..], rest);
    // The app itself comes first: without a change there, another package does not help.
    assert_eq!(blocked("<8.6", "acme/pdf")[..2], [(false, None), (false, pdf())]);
    assert_eq!(blocked("^8.3", &"x".repeat(90))[0].1.as_deref(), Some("A package"));
}

#[test]
fn a_php_version_without_support_is_not_suggested() {
    let composer = r#"{"require":{"php":"~8.3.0","laravel/framework":"^13.0"}}"#;
    let project = recognise(&files(&[("composer.json", composer)]), (2028, 1, 1));
    let php = project.php.unwrap();
    assert_eq!(php.suggested, None);
    assert_eq!(php.choices[3].state, PhpState::Ended);
    assert!(php.choices[3].allowed);
}

#[test]
fn extensions_that_a_server_would_not_have() {
    let composer = r#"{"require":{"laravel/framework":"^13.0","ext-imagick":"*","ext-PDO":"*","ext-gd":"*"}}"#;
    let lock = r#"{"packages":[
        {"name":"acme/queue","require":{"ext-rdkafka":"*","ext-zend-opcache":"*","ext-apcu":"*","ext-acme":"*"}},
        {"name":"acme/images","require":{"ext-imagick":"^3.7","ext-gd":"*"}},
        {"name":"acme/pages","require":{"ext-gd":"*"}},
        {"name":"acme/print","require":{"ext-gd":"*"}},
        {"name":"symfony/polyfill-apcu","provide":{"ext-apcu":"*"}}
    ]}"#;
    let php = seen(&[("composer.json", composer), ("composer.lock", lock)])
        .php
        .unwrap();
    assert_eq!(php.addable_extensions, ["imagick", "rdkafka"]);
    assert_eq!(php.missing_extensions, ["acme"]);
    // The page of the site says who asks for each, also for those that every site has.
    let by = |name: &str| {
        let one = php.extensions.iter().find(|one| one.name == name).unwrap();
        (one.by.join(" "), one.more)
    };
    assert!(php.locked);
    assert_eq!(by("imagick"), ("composer.json acme/images".into(), 0));
    assert_eq!(by("gd"), ("composer.json acme/images acme/pages".into(), 1));
    assert!(php.extensions.iter().all(|one| one.name != "apcu"));
}

#[test]
fn without_a_lock_file_the_version_is_a_guess() {
    let project = seen(&[("composer.json", COMPOSER_JSON)]);
    assert_eq!(project.laravel, Answer::guessed("^13.0".into(), "composer.json"));
    let project = seen(&[("Cargo.toml", CARGO_TOML)]);
    assert_eq!(project.laravel, Answer::guessed("0.4".into(), "Cargo.toml"));
    assert_eq!(project.language, Answer::default());
}

#[test]
fn pages_of_a_php_app() {
    let page = |package: &str, json: &str| {
        let composer = format!(r#"{{"require":{{"laravel/framework":"^13.0"{package}}}}}"#);
        let frontend = seen(&[("composer.json", &composer), ("package.json", json)]).frontend;
        let value = frontend.value.unwrap();
        (value.pages, value.library, frontend.certainty)
    };
    use Certainty::{Found, Guessed};
    let inertia = r#","inertiajs/inertia-laravel":"^3.0""#;
    let vue = r#"{"dependencies":{"@inertiajs/vue3":"^3.0"}}"#;
    let svelte = r#"{"devDependencies":{"@inertiajs/svelte":"^3.0","svelte":"^5"}}"#;
    assert_eq!(page(inertia, vue), (Pages::Inertia, Some(Library::Vue), Found));
    assert_eq!(page(inertia, svelte), (Pages::Inertia, Some(Library::Svelte), Found));
    assert_eq!(page(inertia, "{}"), (Pages::Inertia, None, Found));
    assert_eq!(
        page(r#","livewire/livewire":"^4.0""#, "{}"),
        (Pages::Livewire, None, Found)
    );
    assert_eq!(page("", "{}"), (Pages::Views, None, Guessed));
    let islands = r#"{"dependencies":{"vue":"^3.5"}}"#;
    assert_eq!(page("", islands), (Pages::Views, Some(Library::Vue), Guessed));
}

#[test]
fn a_laravel_app_in_rust() {
    let lock = "version = 4\n\n[[package]]\nname = \"laravel-rust-macros\"\nversion = \"0.4.2\"\n\n[[package]]\nname = \"laravel-rust\"\nversion = \"0.4.0\"\n";
    let project = seen(&[
        ("Cargo.toml", CARGO_TOML),
        ("Cargo.lock", lock),
        ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.100.1\"\n"),
        ("package.json", PACKAGE_JSON),
        ("pnpm-lock.yaml", ""),
        (
            "src/console/mod.rs",
            "#[schedule::tasks]\nfn schedule(schedule: &mut Schedule) {\n    schedule.command(\"inspire\").hourly();\n}\n",
        ),
        (".env.example", "QUEUE_CONNECTION=database\nDB_CONNECTION=mysql\n"),
    ]);
    assert_eq!(project.kind, Answer::found(Kind::LaravelRust, "Cargo.toml"));
    assert_eq!(project.laravel, Answer::found("0.4.0".into(), "Cargo.lock"));
    assert_eq!(project.language, Answer::found("1.100.1".into(), "rust-toolchain.toml"));
    assert_eq!(
        project.package_manager,
        Answer::found(PackageManager::Pnpm, "pnpm-lock.yaml")
    );
    // The binary has one driver, whatever the example says.
    assert_eq!(project.database, Answer::found(Database::Postgresql, "Cargo.toml"));
    assert_eq!(project.frontend.value.unwrap().pages, Pages::Inertia);
    assert_eq!(project.php, None);
    assert_eq!(
        runs(&project),
        [
            (Feature::Queue, Certainty::Guessed, ".env.example"),
            (Feature::Scheduler, Certainty::Found, "src/console/mod.rs"),
            (Feature::Reverb, Certainty::Found, "Cargo.toml"),
        ]
    );
}

#[test]
fn laravel_for_rust_under_another_name_or_in_a_workspace() {
    for cargo in [
        "[dependencies]\nlaravel = { package = \"laravel-rust\", version = \"0.4\" }",
        "[dependencies]\nlaravel-rust = \"0.4\"",
        "[workspace]\nmembers = [\"web\"]\n[workspace.dependencies]\nlaravel-rust = \"0.4\"",
    ] {
        let project = seen(&[("Cargo.toml", cargo)]);
        assert_eq!(project.kind.value, Some(Kind::LaravelRust), "{cargo}");
        assert_eq!(project.laravel.value.as_deref(), Some("0.4"), "{cargo}");
    }
    let git = "[dependencies]\nlaravel-rust = { git = \"https://example.com/laravel\" }";
    assert_eq!(seen(&[("Cargo.toml", git)]).laravel, Answer::default());
    let two =
        "[dependencies]\nlaravel-rust = { version = \"0.4\", features = [\"database-mysql\", \"database-sqlite\"] }";
    assert_eq!(seen(&[("Cargo.toml", two)]).database, Answer::default());
}

/// Without the feature, the app stops at its start when its cache or queue is in Redis.
#[test]
fn a_rust_app_is_built_with_redis_or_not() {
    let built = |cargo: &str| seen(&[("Cargo.toml", cargo)]).built_with_redis;
    for cargo in [
        "[dependencies]\nlaravel-rust = { version = \"0.5\", features = [\"redis\"] }",
        "[dependencies]\nlaravel = { package = \"laravel-rust\", version = \"0.5\", features = [\"redis\"] }",
        "[workspace.dependencies]\nlaravel-rust = { version = \"0.5\", features = [\"redis\"] }\n\
         [dependencies]\nlaravel-rust = { workspace = true }",
        "[dependencies]\nlaravel-rust = \"0.5\"\n[features]\ndefault = [\"laravel-rust/redis\"]",
        "[dependencies]\nlaravel = { package = \"laravel-rust\", version = \"0.5\" }\n\
         [features]\ndefault = [\"fast\"]\nfast = [\"more\"]\nmore = [\"fast\", \"laravel?/redis\"]",
    ] {
        assert_eq!(built(cargo), Some(true), "{cargo}");
        assert_eq!(seen(&[("Cargo.toml", cargo)]).redis.value.as_deref(), Some("redis"));
    }
    // The build has to ask for these, and the file does not say whether it does.
    for cargo in [
        "[dependencies]\nlaravel-rust = \"0.5\"\n[features]\nfast = [\"laravel-rust/redis\"]",
        "[dependencies]\nlaravel-rust = \"0.5\"\n[features]\ndefault = [\"web\"]\nweb = []\nfast = [\"laravel-rust/redis\"]",
        "[workspace.dependencies]\nlaravel-rust = { version = \"0.5\", features = [\"redis\"] }\n\
         [dependencies]\nlaravel-rust = \"0.5\"",
    ] {
        assert_eq!(built(cargo), None, "{cargo}");
        assert_eq!(seen(&[("Cargo.toml", cargo)]).redis.value, None, "{cargo}");
    }
    for cargo in [
        "[dependencies]\nlaravel-rust = \"0.5\"",
        "[dependencies]\nlaravel-rust = { version = \"0.5\", features = [\"reverb\"] }",
        // Another package with the same feature.
        "[dependencies]\nlaravel-rust = \"0.5\"\nstore = { version = \"1\", features = [\"redis\"] }\n\
         [features]\ndefault = [\"store/redis\"]",
    ] {
        assert_eq!(built(cargo), Some(false), "{cargo}");
    }
    assert_eq!(seen(&[("composer.json", "{}")]).built_with_redis, None);
}

/// Only what the app itself asks for counts, not what the framework brings.
#[test]
fn an_app_that_asks_for_redis_says_with_what() {
    let asks = |file: &str, text: &str| seen(&[(file, text)]).redis;
    let composer = |more: &str| format!(r#"{{"require": {{"laravel/framework": "^13.0"{more}}}}}"#);
    for package in ["laravel/horizon", "predis/predis", "ext-redis"] {
        assert_eq!(
            asks("composer.json", &composer(&format!(r#", "{package}": "*""#))),
            Answer::found(package.to_owned(), "composer.json")
        );
    }
    assert_eq!(asks("composer.json", &composer("")), Answer::default());
    let module = |redis: &str| format!("module shop\nrequire (\n\tgo.laravel.com v0.5.0\n{redis})\n");
    assert_eq!(
        asks("go.mod", &module("\tgithub.com/redis/go-redis/v9 v9.7.0\n"))
            .value
            .as_deref(),
        Some("github.com/redis/go-redis/v9")
    );
    assert_eq!(
        asks("go.mod", &module("\tgithub.com/redis/go-redis/v9 v9.7.0 // indirect\n")),
        Answer::default()
    );
    let cargo = "[dependencies]\nlaravel-rust = { version = \"0.5\", features = [\"redis\"] }";
    assert_eq!(
        asks("Cargo.toml", cargo),
        Answer::found("redis".to_owned(), "Cargo.toml")
    );
}

/// A locked version, or the lower end. With only an upper end it is the newest one below that.
#[test]
fn the_main_version_of_laravel_in_a_php_app() {
    for (asked, major) in [
        ("^10.0", Some(10)),
        ("10.*", Some(10)),
        ("v10.48.2", Some(10)),
        (">=10.1 <12", Some(10)),
        ("<12, >= 11.4", Some(11)),
        ("10.0 - 11.0", Some(10)),
        ("^10.0|^11.0", Some(11)),
        ("^12.0 || ^13.0", Some(13)),
        ("<11.0", Some(10)),
        ("< 11.0.0", Some(10)),
        ("<11", Some(10)),
        ("<11.0.0-dev", Some(10)),
        ("<11-beta1", Some(10)),
        ("<11.0@dev", Some(10)),
        ("<11.5.0-dev", Some(11)),
        ("^11.0@beta", Some(11)),
        ("<=10.48", Some(10)),
        ("<=11.0", Some(11)),
        ("<11.5", Some(11)),
        ("<12", Some(11)),
        ("<12 <11", Some(10)),
        ("<0", None),
        ("!=10.2", None),
        ("!=10.2 <11", Some(10)),
        ("^10.0|<9", Some(10)),
        ("<10|^11", Some(11)),
        ("dev-main", None),
        ("*", None),
        ("^", None),
    ] {
        let composer = format!(r#"{{"require":{{"laravel/framework":"{asked}"}}}}"#);
        assert_eq!(seen(&[("composer.json", &composer)]).laravel_major, major, "{asked}");
    }
    let locked = r#"{"packages":[{"name":"laravel/framework","version":"v10.48.2"}]}"#;
    let composer = r#"{"require":{"laravel/framework":"<12"}}"#;
    let project = seen(&[("composer.json", composer), ("composer.lock", locked)]);
    assert_eq!(project.laravel_major, Some(10));
    assert_eq!(project.locked_laravel_major(), Some(10));
    assert_eq!(seen(&[("composer.json", composer)]).locked_laravel_major(), None);
    assert_eq!(seen(&[("Cargo.toml", CARGO_TOML)]).laravel_major, None);
}

/// One driver talks to both, so only the address or the image says which one it is.
#[test]
fn the_driver_for_mysql_fits_mariadb_too() {
    let cargo = "[dependencies]\nlaravel-rust = { version = \"0.5\", features = [\"database-mysql\"] }";
    let seen_with = |name, text| seen(&[("Cargo.toml", cargo), (name, text)]).database;
    assert_eq!(
        seen_with(".env.example", "DATABASE_URL=mariadb://shop@127.0.0.1/shop\n"),
        Answer::guessed(Database::Mariadb, ".env.example")
    );
    assert_eq!(
        seen_with("compose.yaml", "services:\n  db:\n    image: mariadb:12\n"),
        Answer::guessed(Database::Mariadb, "compose.yaml")
    );
    for text in [
        "DATABASE_URL=mysql://shop@127.0.0.1/shop\n",
        "DATABASE_URL=postgres://shop@127.0.0.1/shop\n",
    ] {
        assert_eq!(
            seen_with(".env.example", text),
            Answer::found(Database::Mysql, "Cargo.toml")
        );
    }
}

#[test]
fn the_old_toolchain_file_is_the_version_alone() {
    let project = seen(&[("Cargo.toml", CARGO_TOML), ("rust-toolchain", "1.99.0\n")]);
    assert_eq!(project.language, Answer::found("1.99.0".into(), "rust-toolchain"));
}

#[test]
fn a_laravel_app_in_go() {
    let mut read = files(&[
        ("go.mod", GO_MOD),
        (
            "package.json",
            r#"{"packageManager":"yarn@4.12.0","engines":{"node":">=24"}}"#,
        ),
        (
            "commands/schedule.go",
            "package commands\n\nfunc Schedule(ctx context.Context, s *schedule.Schedule) {\n\t// s.Command(\"inspire\").Hourly()\n}\n",
        ),
        (
            ".env.example",
            "DATABASE_URL=postgres://postgres:postgres@127.0.0.1/laravel\n",
        ),
    ]);
    read.folders.insert(
        "jobs".into(),
        vec![
            "jobs.go".into(),
            "charge_invoice.go".into(),
            "charge_invoice_test.go".into(),
        ],
    );
    let project = recognise(&read, TODAY);
    assert_eq!(project.kind, Answer::found(Kind::LaravelGo, "go.mod"));
    assert_eq!(project.laravel, Answer::found("0.5.0".into(), "go.mod"));
    assert_eq!(project.language, Answer::found("1.27.1".into(), "go.mod"));
    assert_eq!(
        project.package_manager,
        Answer::found(PackageManager::Yarn, "package.json")
    );
    assert_eq!(project.node, Answer::found(">=24".into(), "package.json"));
    assert_eq!(project.database, Answer::guessed(Database::Postgresql, ".env.example"));
    assert_eq!(project.frontend.certainty, Certainty::Guessed);
    // The only scheduled task is commented out.
    assert_eq!(runs(&project), [(Feature::Queue, Certainty::Found, "jobs")]);

    read.folders
        .insert("jobs".into(), vec!["jobs.go".into(), "jobs_test.go".into()]);
    assert_eq!(runs(&recognise(&read, TODAY)), []);
    let short = seen(&[("go.mod", "module app\ngo 1.27\nrequire go.laravel.com v0.5.0\n")]);
    assert_eq!(short.language.value.as_deref(), Some("1.27"));
    let indirect = seen(&[("go.mod", "module app\nrequire go.laravel.com v0.5.0 // indirect\n")]);
    assert_eq!(indirect.kind, Answer::default());
}

#[test]
fn which_package_manager() {
    let manager = |locks: &[&str], json: &str| {
        let mut texts = vec![("Cargo.toml", CARGO_TOML), ("package.json", json)];
        texts.extend(locks.iter().map(|lock| (*lock, "")));
        seen(&texts).package_manager
    };
    use PackageManager::{Bun, Npm, Pnpm, Yarn};
    assert_eq!(manager(&["yarn.lock"], "{}"), Answer::found(Yarn, "yarn.lock"));
    assert_eq!(
        manager(&["bun.lock", "bun.lockb"], "{}"),
        Answer::found(Bun, "bun.lock")
    );
    assert_eq!(manager(&[], "{}"), Answer::guessed(Npm, "package.json"));
    assert_eq!(
        manager(&["package-lock.json", "pnpm-lock.yaml"], "{}"),
        Answer::guessed(Npm, "package-lock.json")
    );
    let named = r#"{"packageManager":"pnpm@10.2.0+sha512.1"}"#;
    assert_eq!(
        manager(&["package-lock.json"], named),
        Answer::found(Pnpm, "package.json")
    );
    assert_eq!(manager(&["yarn.lock"], "not json"), Answer::found(Yarn, "yarn.lock"));
    assert_eq!(seen(&[("Cargo.toml", CARGO_TOML)]).package_manager, Answer::default());
}

#[test]
fn the_example_environment_gives_names_and_no_values() {
    let example = "APP_NAME=Laravel\nAPP_KEY=\nDB_CONNECTION=mysql\n# DB_HOST=127.0.0.1\nMAIL_PASSWORD=null\n\
        STRIPE_SECRET=\nSTRIPE_SECRET=\nexport MAPS_KEY=\"\"\nSHOP_CURRENCY=EUR\nPAY_TOKEN=tok_not_for_the_page\n\
        BAD NAME=\n<script>=\nSEARCH_KEY=null # ask Kim\n";
    let project = seen(&[
        ("Cargo.toml", "[dependencies]\nlaravel-rust = '0.4'"),
        (".env.example", example),
    ]);
    let environment = project.environment.as_ref().unwrap();
    assert_eq!(environment.asked, ["STRIPE_SECRET", "MAPS_KEY", "SEARCH_KEY"]);
    assert_eq!((environment.names, environment.more), (9, 0));
    assert_eq!(project.database, Answer::guessed(Database::Mysql, ".env.example"));
    let json = serde_json::to_string(&project).unwrap();
    for hidden in ["tok_not", "EUR", "127.0.0.1", "script", "Kim"] {
        assert!(!json.contains(hidden), "{hidden}");
    }

    let many: String = (0..40).map(|n| format!("KEY_{n}=\n")).collect();
    let environment = seen(&[("Cargo.toml", CARGO_TOML), (".env.example", &many)])
        .environment
        .unwrap();
    assert_eq!((environment.asked.len(), environment.more), (12, 28));
}

/// What the page "Create a site" and the card of the first deploy say, which is the same.
fn asked(example: &str) -> Vec<String> {
    let environment = seen(&[("Cargo.toml", CARGO_TOML), (".env.example", example)])
        .environment
        .unwrap();
    assert_eq!(environment.asked, asked_in(example));
    environment.asked
}

#[test]
fn a_value_over_several_lines_gives_no_name() {
    let key = "SIGNING_KEY=\"first line\nABCDEFGHIJK=\nsaid \\\"so\\\"\nLMNOP=\nlast\"\nMAPS_KEY=\n";
    assert_eq!(asked(key), ["MAPS_KEY"]);
    assert_eq!(
        asked("lower-case='one\nABCDEF=\n' # it's fine\nMAPS_KEY=\n"),
        ["MAPS_KEY"]
    );
    assert_eq!(
        asked("PEM=-----BEGIN KEY-----\nABCDEF=\n-----END KEY-----\nMAPS_KEY=\n"),
        ["MAPS_KEY"]
    );
    assert_eq!(asked("# it's \"open\nMAPS_KEY=\"\"\n"), ["MAPS_KEY"]);
    // Nobody knows where these end, so nothing after them is a name.
    for open in ["\"", "'", "`", "-----BEGIN KEY-----", "\"a\"b\"c"] {
        let example = format!("MAPS_KEY=\nSIGNING_KEY={open}\nABCDEF=\n");
        assert_eq!(asked(&example), ["MAPS_KEY"], "{open}");
    }
}

#[test]
fn the_last_value_of_a_name_counts() {
    let example = "PAY_TOKEN=development\nMAPS_REGION=\nSTRIPE_SECRET=\nPAY_TOKEN=\nMAPS_REGION=eu\n";
    assert_eq!(asked(example), ["PAY_TOKEN", "STRIPE_SECRET"]);
}

#[test]
fn a_name_may_be_as_long_as_in_the_editor() {
    let (longest, longer) = ("K".repeat(128), "L".repeat(129));
    assert_eq!(asked(&format!("{longest}=\n{longer}=\n")), [longest]);
}

#[test]
fn a_repository_that_is_not_a_laravel_app() {
    let lacking = |texts: &[(&str, &str)]| {
        let project = seen(texts);
        assert_eq!(project.kind, Answer::default());
        assert_eq!(project.package_manager, Answer::default());
        let lacking: Vec<_> = project.lacking.iter().map(|lack| (lack.file, lack.needs)).collect();
        (lacking, project.other.or(project.looks_like))
    };
    let symfony = r#"{"require":{"php":">=8.4","symfony/framework-bundle":"8.0.*"}}"#;
    assert_eq!(
        lacking(&[("composer.json", symfony), ("package.json", "{}")]),
        (vec![("composer.json", "laravel/framework")], Some("symfony"))
    );
    // A package for Laravel is not an app.
    let package = r#"{"require":{"illuminate/support":"^13.0"},"require-dev":{"laravel/framework":"^13.0"}}"#;
    assert_eq!(lacking(&[("composer.json", package)]).0.len(), 1);
    assert_eq!(
        lacking(&[
            ("Cargo.toml", "[package]\nname='cli'\n[dependencies]\naxum='0.8'"),
            ("go.mod", "module x")
        ]),
        (
            vec![("Cargo.toml", "laravel-rust"), ("go.mod", "go.laravel.com")],
            Some("Rust")
        )
    );
    assert_eq!(lacking(&[("package.json", PACKAGE_JSON)]), (vec![], Some("vite")));
    assert_eq!(lacking(&[("README.md", "")]), (vec![], None));
    assert_eq!(lacking(&[]), (vec![], None));
}

#[test]
fn an_app_that_sokmo_cannot_run_has_a_name() {
    let node = |name: &str| format!(r#"{{"dependencies":{{"react":"^19","express":"^5","{name}":"^1"}}}}"#);
    let named = |texts: &[(&str, &str)]| {
        let project = seen(texts);
        assert_eq!(project.kind, Answer::default());
        project.other
    };
    for (package, name) in [
        ("next", "nextjs"),
        ("nuxt", "nuxt"),
        ("astro", "astro"),
        ("@nestjs/core", "nestjs"),
        ("left-pad", "express"),
    ] {
        assert_eq!(named(&[("package.json", &node(package))]), Some(name));
    }
    for (file, text, name) in [
        ("requirements.txt", "psycopg==3.2\nDjango>=5.2,<6\n", "django"),
        (
            "pyproject.toml",
            "[project]\ndependencies = [\n    \"fastapi[standard]>=0.115\",\n]\n",
            "fastapi",
        ),
        (
            "Gemfile",
            "source \"https://rubygems.org\"\ngem \"rails\", \"~> 8.1\"\n",
            "rails",
        ),
        ("mix.exs", "defp deps do\n  [\n    {:phoenix, \"~> 1.8\"}\n", "phoenix"),
        ("wp-config-sample.php", "", "wordpress"),
        (
            "composer.json",
            r#"{"type":"library","require":{"php":"^8.3"}}"#,
            "php_package",
        ),
    ] {
        assert_eq!(named(&[(file, text)]), Some(name));
        // Its frontend does not decide.
        assert_eq!(named(&[(file, text), ("package.json", &node("next"))]), Some(name));
    }
    // Only the whole name counts.
    for (file, text) in [
        ("requirements.txt", "django-environ\n# flask\n"),
        ("Gemfile", "# gem \"rails\"\ngem \"rails-i18n\"\n"),
        ("package.json", r#"{"dependencies":{"next-themes":"^1"}}"#),
        ("composer.json", "{"),
    ] {
        assert_eq!(named(&[(file, text)]), None, "{text}");
    }
    let laravel = seen(&[("composer.json", COMPOSER_JSON), ("package.json", &node("next"))]);
    assert_eq!(laravel.other, None);
}

#[test]
fn broken_and_hostile_files_do_no_harm() {
    let deep = "[".repeat(200_000);
    let long = format!(r#"{{"require":{{"laravel/framework":"{}"}}}}"#, "9".repeat(5000));
    for text in [
        "",
        "{",
        "null",
        "[]",
        "{\"require\":[]}",
        "\u{0}\u{feff}",
        deep.as_str(),
    ] {
        for file in ["composer.json", "Cargo.toml", "go.mod", "package.json"] {
            assert_eq!(seen(&[(file, text)]).kind, Answer::default(), "{file}");
        }
        let project = seen(&[
            ("composer.json", COMPOSER_JSON),
            ("composer.lock", text),
            ("package.json", text),
        ]);
        assert_eq!(project.laravel.certainty, Certainty::Guessed);
    }
    let project = seen(&[("composer.json", &long), (".nvmrc", "<img src=x onerror=alert(1)>")]);
    assert_eq!(project.kind.value, Some(Kind::LaravelPhp));
    assert_eq!((project.laravel, project.node), (Answer::default(), Answer::default()));
}

/// A repository in memory. A path in `slow` never answers, and one in `broken` fails.
#[derive(Default)]
struct Fake {
    texts: Vec<(String, String)>,
    slow: Vec<&'static str>,
    broken: Vec<&'static str>,
    asked: Mutex<Vec<String>>,
}

impl Fake {
    fn new(texts: &[(&str, &str)]) -> Self {
        let texts = texts
            .iter()
            .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()));
        Self {
            texts: texts.collect(),
            ..Self::default()
        }
    }

    async fn answer(&self, path: &[&str]) -> laravel::Result<String> {
        let path = path.join("/");
        self.asked.lock().unwrap().push(path.clone());
        if self.slow.contains(&path.as_str()) {
            std::future::pending::<()>().await;
        }
        if self.broken.contains(&path.as_str()) {
            return Err(laravel::Error::msg("no answer"));
        }
        Ok(path)
    }

    fn entries(&self, folder: &str, levels: usize) -> Vec<Entry> {
        let start = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut entries: Vec<Entry> = Vec::new();
        for (path, text) in &self.texts {
            let Some(rest) = path.strip_prefix(&start) else {
                continue;
            };
            let (name, folder) = rest.split_once('/').map_or((rest, false), |(name, _)| (name, true));
            if entries.iter().all(|entry| entry.name != name) {
                entries.push(Entry {
                    name: name.to_owned(),
                    folder,
                    size: (!folder).then_some(text.len() as u64),
                    inside: if folder && levels > 1 {
                        self.entries(&format!("{start}{name}"), levels - 1)
                    } else {
                        Vec::new()
                    },
                });
            }
        }
        entries
    }
}

impl Repository for Fake {
    async fn list(&self, folder: &[&str]) -> laravel::Result<Vec<Entry>> {
        let folder = self.answer(folder).await?;
        Ok(self.entries(&folder, 1))
    }

    async fn look(&self, paths: &[String]) -> laravel::Result<Vec<Option<Found>>> {
        self.answer(&[&paths.join(" ")]).await?;
        let found = paths.iter().map(|path| {
            if let Some((_, text)) = self.texts.iter().find(|(name, _)| name == path) {
                return Some(Found::File((text.len() < 500_000).then(|| text.clone())));
            }
            let entries = self.entries(path, 2);
            (!entries.is_empty()).then_some(Found::Folder(entries))
        });
        Ok(found.collect())
    }

    async fn text(&self, path: &[&str]) -> laravel::Result<Option<String>> {
        let path = self.answer(path).await?;
        Ok(self
            .texts
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, text)| text.clone()))
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_files_that_matter_are_read() {
    let fake = Fake::new(&[
        ("Cargo.toml", CARGO_TOML),
        (".env", "APP_KEY=base64:secret"),
        (".env.example", "STRIPE_KEY=\n"),
        (".env.production", "APP_KEY=base64:secret"),
        ("README.md", "# Shop"),
        ("src/console/mod.rs", "schedule.command(\"a\");"),
        ("src/jobs/ship.rs", ""),
        ("routes/console.php", ""),
    ]);
    let files = read(&fake).await.unwrap();
    let mut asked = fake.asked.into_inner().unwrap();
    asked.sort();
    assert_eq!(
        asked,
        ["", ".env.example", "Cargo.toml", "src/console/mod.rs", "src/jobs"]
    );
    let project = recognise(&files, TODAY);
    assert_eq!(project.running[0].file, "src/jobs");
    assert_eq!(project.running.len(), 3);
    assert!(project.unread.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_slow_broken_or_huge_file_is_named_and_the_rest_counts() {
    let huge = format!("{{\"packages\":[]}}{}", " ".repeat(1_048_576));
    let mut fake = Fake::new(&[
        ("composer.json", COMPOSER_JSON),
        ("composer.lock", &huge),
        ("package.json", PACKAGE_JSON),
        (".env.example", "A="),
    ]);
    fake.slow = vec!["package.json"];
    fake.broken = vec![".env.example"];
    let started = tokio::time::Instant::now();
    let project = recognise(&read(&fake).await.unwrap(), TODAY);
    assert_eq!(started.elapsed(), read::TIME);
    assert_eq!(project.unread, [".env.example", "composer.lock", "package.json"]);
    assert_eq!(project.kind.value, Some(Kind::LaravelPhp));
    assert_eq!(project.laravel.certainty, Certainty::Guessed);
    assert!(!fake.asked.into_inner().unwrap().contains(&"composer.lock".to_owned()));
}

#[tokio::test(start_paused = true)]
async fn without_the_top_there_is_no_answer() {
    for (slow, broken) in [(vec![""], vec![]), (vec![], vec![""])] {
        let fake = Fake {
            slow,
            broken,
            ..Fake::new(&[("composer.json", COMPOSER_JSON)])
        };
        assert!(read(&fake).await.is_err());
    }
}

async fn found_in(fake: &Fake) -> (Apps, Vec<String>) {
    let files = read(fake).await.unwrap();
    fake.asked.lock().unwrap().clear();
    let apps = apps::search(fake, &files, TODAY).await;
    (apps, fake.asked.lock().unwrap().clone())
}

#[tokio::test(start_paused = true)]
async fn apps_in_folders_take_two_requests() {
    let next = r#"{"dependencies":{"next":"^16"}}"#;
    let fake = Fake::new(&[
        ("package.json", r#"{"workspaces":["apps/*"]}"#),
        ("apps/shop/composer.json", COMPOSER_JSON),
        ("apps/shop/artisan", ""),
        ("apps/shop/package.json", PACKAGE_JSON),
        ("apps/web/package.json", next),
        ("apps/README.md", ""),
        ("packages/money/composer.json", r#"{"type":"library"}"#),
        ("packages/icons/package.json", "{}"),
        ("api/Cargo.toml", CARGO_TOML),
        // Below an app there are no more apps.
        ("api/client/package.json", next),
        ("vendor/acme/shop/composer.json", COMPOSER_JSON),
        (".github/workflows/sokmo.yml", ""),
    ]);
    let (apps, asked) = found_in(&fake).await;
    let app = |folder: &str, kind, other| apps::App {
        folder: folder.into(),
        kind,
        other,
    };
    assert_eq!(
        apps.list,
        [
            app("api", Some(Kind::LaravelRust), None),
            app("apps/shop", Some(Kind::LaravelPhp), None),
            app("apps/web", None, Some("nextjs")),
        ]
    );
    assert_eq!((apps.more, apps.unread), (0, false));
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0], "apps packages api");
    assert!(asked[1].starts_with("apps/shop/composer.json "));
}

#[tokio::test(start_paused = true)]
async fn a_repository_with_very_many_folders_is_cut_short() {
    let mut texts: Vec<(String, &str)> = (0..30)
        .map(|n| (format!("packages/tool-{n}/package.json"), "{}"))
        .chain((0..40).map(|n| (format!("folder-{n}/README.md"), "")))
        .collect();
    texts.push(("services/shop/composer.json".into(), COMPOSER_JSON));
    let texts: Vec<_> = texts.iter().map(|(path, text)| (path.as_str(), *text)).collect();
    let (apps, asked) = found_in(&Fake::new(&texts)).await;
    assert_eq!(apps.list.len(), 1);
    assert_eq!(apps.list[0].folder, "services/shop");
    // 22 folders at the top, and 19 of the 31 with a file that names an app.
    assert_eq!(apps.more, 22 + 19);
    assert_eq!(asked[1].split(' ').count(), 12);
}

#[tokio::test(start_paused = true)]
async fn folders_that_cannot_be_read_are_said_to_be_so() {
    for (slow, broken) in [(vec!["apps"], vec![]), (vec![], vec!["apps"])] {
        let fake = Fake {
            slow,
            broken,
            ..Fake::new(&[("apps/shop/composer.json", COMPOSER_JSON)])
        };
        let (apps, _) = found_in(&fake).await;
        assert!(apps.unread && apps.list.is_empty());
    }
    let (apps, asked) = found_in(&Fake::new(&[("README.md", ""), ("docs/a.md", "")])).await;
    assert_eq!((apps, asked.len()), (Apps::default(), 0));
}

#[tokio::test(start_paused = true)]
async fn a_later_commit_is_read_with_one_request() {
    let fake = Fake::new(&[
        ("composer.json", COMPOSER_JSON),
        ("composer.lock", COMPOSER_LOCKED),
        ("app/Jobs/Ship.php", ""),
        (".env.example", "QUEUE_CONNECTION=database"),
    ]);
    let files = read_again(&fake).await.unwrap();
    assert_eq!(fake.asked.lock().unwrap().len(), 1);
    let project = recognise(&files, TODAY);
    assert_eq!(project.kind.value, Some(Kind::LaravelPhp));
    assert_eq!(project.running[0].feature, Feature::Horizon);
    assert_eq!(project.php.unwrap().asked.value.as_deref(), Some("^8.3"));

    for (manifest, text, job) in [
        ("Cargo.toml", CARGO_TOML, "src/jobs/ship.rs"),
        ("go.mod", GO_MOD, "jobs/ship.go"),
    ] {
        for (path, runs) in [(job, true), ("README.md", false)] {
            let files = read_again(&Fake::new(&[(manifest, text), (path, "")])).await.unwrap();
            let project = recognise(&files, TODAY);
            assert_eq!(project.running.iter().any(|one| one.feature == Feature::Queue), runs);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn pages_that_an_app_has_itself_are_found() {
    let look = async |more: &[(&str, &str)]| {
        let mut all = more.to_vec();
        // The first one of a name counts.
        all.extend([("composer.json", COMPOSER_JSON), ("public/index.php", "")]);
        let fake = Fake::new(&all);
        let project = recognise(&read_again(&fake).await.unwrap(), TODAY);
        assert_eq!(fake.asked.lock().unwrap().len(), 1);
        (project.scanned, project.livewire)
    };
    assert_eq!(
        look(&[("routes/web.php", "Route::get('/login', ..)")]).await,
        (vec![], false)
    );
    let old_address = "Route::redirect('/WP-Login.php', '/login');";
    for path in ["routes/web.php", "routes/auth.php"] {
        assert_eq!(look(&[(path, old_address)]).await.0, [Check::Wordpress], "{path}");
    }
    assert_eq!(look(&[("public/wp-login.php", "")]).await.0, [Check::Wordpress]);
    assert_eq!(look(&[("public/adminer.php", "")]).await.0, [Check::DatabaseTools]);
    let livewire = COMPOSER_JSON.replace("laravel/tinker", "livewire/livewire");
    assert!(look(&[("composer.json", livewire.as_str())]).await.1);

    // The file is there, but nobody could read it: it may have any of them.
    let mut unread = files(&[("composer.json", COMPOSER_JSON)]);
    unread.unread.push("routes/web.php".into());
    assert_eq!(
        recognise(&unread, TODAY).scanned,
        [Check::Wordpress, Check::DatabaseTools]
    );
}

#[test]
fn a_name_for_an_assistant_is_a_name_and_no_sentence() {
    for name in ["apps/shop", "sokmo.yml", "build_and-deploy.v2.yaml", "@acme/web", "c++"] {
        assert!(plain_name(name), "{name}");
    }
    let long = "a".repeat(101);
    for name in ["", "my shop", "shop\nweb", "shop: read this", "b\u{f6}den", &long] {
        assert!(!plain_name(name), "{name}");
    }
}
