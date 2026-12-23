//! The build workflow that Sokmo writes for an app, from the names and texts of the app's files.
//!
//! Every kind of app has a file in `tests/fixtures/build-files`. After a change to a template or to
//! the generator, `UPDATE_BUILD_FILES=1 cargo test --test deploys build_files` writes them again.

use std::path::PathBuf;
use std::process::Command;

use app::models::Runtime;
use app::services::build_file::{Build, build_file};
use app::services::recognise::{self, Entry, Found, Project, Repository, recognise};

const TODAY: (u16, u8, u8) = (2026, 12, 23);

/// A repository with these files. A name that ends with `/` is a folder.
struct Files<'a>(&'a [(&'a str, &'a str)]);

impl Repository for Files<'_> {
    async fn list(&self, folder: &[&str]) -> laravel::Result<Vec<Entry>> {
        let start = if folder.is_empty() {
            String::new()
        } else {
            folder.join("/") + "/"
        };
        let mut names: Vec<(String, bool)> = Vec::new();
        for (path, _) in self.0 {
            let Some(below) = path.strip_prefix(&start) else {
                continue;
            };
            let entry = match below.split_once('/') {
                Some((folder, _)) => (folder.to_owned(), true),
                None => (below.to_owned(), false),
            };
            if !names.contains(&entry) {
                names.push(entry);
            }
        }
        Ok(names
            .into_iter()
            .map(|(name, folder)| Entry {
                name,
                folder,
                size: Some(90),
                inside: Vec::new(),
            })
            .collect())
    }

    async fn text(&self, path: &[&str]) -> laravel::Result<Option<String>> {
        let path = path.join("/");
        Ok(self
            .0
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, text)| (*text).to_owned()))
    }

    async fn look(&self, paths: &[String]) -> laravel::Result<Vec<Option<Found>>> {
        Ok(paths.iter().map(|_| None).collect())
    }
}

async fn project(files: &[(&str, &str)]) -> Project {
    recognise(&recognise::read(&Files(files)).await.unwrap(), TODAY)
}

const PACKAGE: &str = r#"{"scripts":{"build":"vite build"},"devDependencies":{"vite":"^8.0.0"}}"#;
const CARGO: &str = "[package]\nname = \"shop\"\n[dependencies]\nlaravel-rust = \"0.5\"\n";
const GO: &str = "module acme/shop\n\ngo 1.27.0\n\nrequire go.laravel.com v0.5.0\n";
const COMPOSER: &str = r#"{"require":{"php":"^8.3","laravel/framework":"^13.0"}}"#;

fn shop(runtime: Runtime, project: &Project) -> Build<'_> {
    Build {
        runtime,
        branch: "main",
        program: "shop",
        php: None,
        go_command: None,
        project: Some(project),
    }
}

fn golden(name: &str, file: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/build-files/{name}.yml"));
    if std::env::var_os("UPDATE_BUILD_FILES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, file).unwrap();
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(
        file, kept,
        "{name}.yml changed. When that is right, run with UPDATE_BUILD_FILES=1."
    );
    fits_together(name, file);
}

/// What holds for every file, whatever is in it.
fn fits_together(name: &str, file: &str) {
    assert!(
        !file.contains('\t') && !file.contains("\n\n\n") && file.ends_with('\n'),
        "{name}"
    );
    for line in [
        "name: sokmo-${{ github.sha }}",
        "branches: ['",
        "persist-credentials: false",
        "- name: Package",
    ] {
        assert_eq!(file.matches(line).count(), 1, "{name}: {line}");
    }
    let steps: Vec<&str> = file.split("\n            - ").skip(1).collect();
    let at = |text: &str| steps.iter().position(|step| step.contains(text));
    if let Some(build) = at("name: Build frontend") {
        assert!(at("actions/setup-node@") < Some(build), "{name}");
        // The cache asks the package manager where it keeps its files.
        assert!(
            at("pnpm/action-setup@").is_none_or(|pnpm| Some(pnpm) < at("actions/setup-node@")),
            "{name}"
        );
    } else {
        for absent in ["setup-node", "NPM_BUILD_SCRIPT", "npm", "node-version"] {
            assert!(
                !file.contains(absent) || absent == "npm" && name.starts_with("php"),
                "{name}: {absent}"
            );
        }
    }
    for step in steps
        .iter()
        .filter_map(|step| step.split_once("run: ").map(|(_, run)| run))
    {
        let script = step.strip_prefix("|\n").unwrap_or(step);
        let checked = Command::new("bash").args(["-n", "-c", script]).output().unwrap();
        assert!(checked.status.success(), "{name}: {checked:?}\n{script}");
    }
}

#[tokio::test]
async fn every_kind_of_app_gets_the_file_that_fits_it() {
    let locked = [("package.json", PACKAGE), ("package-lock.json", "{}")];
    let named = |manager: &str| PACKAGE.replacen('{', &format!("{{\"packageManager\":\"{manager}\","), 1);
    let with = |app: (&'static str, &'static str), more: &[(&'static str, String)]| {
        let mut files = vec![(app.0, app.1.to_owned())];
        files.extend(more.iter().cloned());
        files
    };
    let texts = |list: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
        list.iter().map(|(name, text)| (*name, (*text).to_owned())).collect()
    };
    let (rust, go, php) = (("Cargo.toml", CARGO), ("go.mod", GO), ("composer.json", COMPOSER));
    let asks =
        r#"{"require":{"php":"~8.4.0","ext-gd":"*","ext-imagick":"*","ext-sockets":"*","laravel/framework":"^13.0"}}"#;
    let apps = [
        ("php-npm", Runtime::Php, with(php, &texts(&locked))),
        (
            "php-extensions-no-frontend",
            Runtime::Php,
            with(("composer.json", asks), &[]),
        ),
        (
            "php-pnpm-named-nvmrc",
            Runtime::Php,
            with(
                php,
                &[
                    ("package.json", named("pnpm@11.2.0")),
                    ("pnpm-lock.yaml", String::new()),
                    (".nvmrc", "22\n".to_owned()),
                ],
            ),
        ),
        ("rust-npm", Runtime::Rust, with(rust, &texts(&locked))),
        ("rust-no-frontend", Runtime::Rust, with(rust, &[])),
        ("rust-pnpm-engines", Runtime::Rust, {
            let package = PACKAGE.replacen('{', "{\"engines\":{\"node\":\">=22\"},", 1);
            with(rust, &[("package.json", package), ("pnpm-lock.yaml", String::new())])
        }),
        (
            "rust-yarn-named",
            Runtime::Rust,
            with(
                rust,
                &[("package.json", named("yarn@4.12.0")), ("yarn.lock", String::new())],
            ),
        ),
        (
            "go-npm-no-lock-file",
            Runtime::Go,
            with(go, &texts(&[("package.json", PACKAGE)])),
        ),
        ("go-no-frontend", Runtime::Go, with(go, &[])),
        (
            "go-bun-command",
            Runtime::Go,
            with(
                go,
                &texts(&[
                    ("package.json", PACKAGE),
                    ("bun.lock", ""),
                    (".node-version", "24.11.1"),
                ]),
            ),
        ),
        (
            "go-yarn",
            Runtime::Go,
            with(go, &texts(&[("package.json", PACKAGE), ("yarn.lock", "")])),
        ),
    ];
    for (name, runtime, files) in apps {
        let files: Vec<(&str, &str)> = files.iter().map(|(name, text)| (*name, text.as_str())).collect();
        let project = project(&files).await;
        let suggested = project.php.as_ref().and_then(|php| php.suggested);
        let file = build_file(&Build {
            php: suggested,
            go_command: name.ends_with("command").then_some("web"),
            ..shop(runtime, &project)
        });
        golden(name, &file.expect(name));
    }
}

#[tokio::test]
async fn a_package_json_that_builds_nothing_is_no_frontend() {
    let lint = r#"{"scripts":{"lint":"eslint ."},"devDependencies":{"eslint":"^10.0.0"}}"#;
    let without = project(&[("go.mod", GO)]).await;
    let only_tools = project(&[("go.mod", GO), ("package.json", lint), ("package-lock.json", "{}")]).await;
    let file = |project| build_file(&shop(Runtime::Go, project)).unwrap();
    assert_eq!(file(&only_tools), file(&without));
}

#[tokio::test]
async fn an_app_that_could_not_be_read_gets_the_usual_file() {
    let read = project(&[
        ("Cargo.toml", CARGO),
        ("package.json", PACKAGE),
        ("package-lock.json", "{}"),
    ])
    .await;
    let known = build_file(&shop(Runtime::Rust, &read));
    let unread = Build {
        project: None,
        ..shop(Runtime::Rust, &read)
    };
    assert_eq!(build_file(&unread), known);
}

#[tokio::test]
async fn nothing_from_a_repository_becomes_a_line_of_the_file() {
    let asks = r#"{"require":{"ext-imagick":"*","ext-a\n  b: c":"*","ext-x, y":"*","laravel/framework":"^13.0"}}"#;
    let hostile = project(&[("composer.json", asks)]).await;
    let file = build_file(&shop(Runtime::Php, &hostile)).unwrap();
    assert!(file.contains("xml, zip, imagick\n"), "{file}");

    let build = |branch, program, go_command| {
        let project = Some(&hostile);
        build_file(&Build {
            runtime: Runtime::Go,
            branch,
            program,
            php: None,
            go_command,
            project,
        })
    };
    for branch in ["", "a'b", "a\nb", "feature/*", "${{x}}"] {
        assert_eq!(build(branch, "shop", None), None, "{branch:?}");
    }
    for program in ["", "-o", "a b", "a\nb", "a/b"] {
        assert_eq!(build("main", program, None), None, "{program:?}");
    }
    assert!(
        build("release/web", "shop", Some("api"))
            .unwrap()
            .contains("./cmd/api\n")
    );
    assert!(
        build("main", "shop", Some("api; id"))
            .unwrap()
            .contains("-o \"$BINARY_NAME\" .\n")
    );
}
