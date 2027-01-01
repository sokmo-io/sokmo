//! The build workflow for one app, made from the templates in `ops/github-actions`.
//!
//! The templates are the only source: they build an app with npm, and this changes the lines that are
//! different for the app that Sokmo found. The page and the MCP tools give out the same file.

use sokmo_engine::php::PhpVersion;

use crate::models::Runtime;
use sokmo_engine::build::PackageManager;

use crate::services::recognise::Project;

const PHP: &str = include_str!("../../ops/github-actions/deploy-php.yml");
const RUST: &str = include_str!("../../ops/github-actions/deploy-rust.yml");
const GO: &str = include_str!("../../ops/github-actions/deploy-go.yml");

/// Where the file goes in the repository.
pub const PATH: &str = ".github/workflows/sokmo.yml";

const SETUP_NODE: &str = "            - uses: actions/setup-node@v7
              with:
                  node-version: 24
                  cache: npm

";
const INSTALL: &str = "                  npm ci\n";
const RUN: &str = "npm run \"$NPM_BUILD_SCRIPT\"";
const PHP_EXTENSIONS: &str = "pdo_sqlite, redis, xml, zip";
const EXTENSIONS_NOTE: &str = "# The extensions that Sokmo installs on the server.";

/// What the file is for. Everything besides the branch has a value that works without it.
pub struct Build<'a> {
    pub runtime: Runtime,
    pub branch: &'a str,
    /// The program's name, for Rust and Go.
    pub program: &'a str,
    /// The PHP version of the site.
    pub php: Option<PhpVersion>,
    /// The folder in `cmd` that a Go app is built from.
    pub go_command: Option<&'a str>,
    /// `None` when Sokmo could not read the app: then it is one with npm.
    pub project: Option<&'a Project>,
}

/// The name of a program when no file says one: the repository's own, as the create page fills it in.
pub fn program_of(repository: &str) -> String {
    let name = repository.rsplit('/').next().unwrap_or_default();
    let name = name.strip_suffix(".git").unwrap_or(name);
    let plain = |c: char| {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
            c
        } else {
            '-'
        }
    };
    let name: String = name.chars().map(plain).collect();
    name.trim_start_matches('-').chars().take(64).collect()
}

/// The file, or `None` for a branch or a program that cannot stand in it. Each text that comes from the
/// repository is checked, because a line break in it would be a line of the workflow.
pub fn build_file(build: &Build) -> Option<String> {
    let plain = |text: &str, more: &str| {
        (1..=200).contains(&text.len()) && text.chars().all(|c| c.is_ascii_alphanumeric() || more.contains(c))
    };
    if !plain(build.branch, "._/-") {
        return None;
    }
    let (template, language) = match build.runtime {
        Runtime::Unknown => return None,
        Runtime::Php => (PHP, "Laravel PHP"),
        Runtime::Rust => (RUST, "Laravel for Rust"),
        Runtime::Go => (GO, "Laravel for Go"),
    };
    let mut file = Lines(template.to_owned());
    file.swap("branches: [main]", &format!("branches: ['{}']", build.branch));
    match build.runtime {
        Runtime::Unknown => return None,
        Runtime::Php => {
            let version = build.php.unwrap_or(PhpVersion::SUGGESTED);
            let suggested = format!("PHP_VERSION: '{}'", PhpVersion::SUGGESTED);
            file.swap(&suggested, &format!("PHP_VERSION: '{version}'"));
            extensions(&mut file, build.project);
        }
        Runtime::Rust | Runtime::Go => {
            if !plain(build.program, "_-") || build.program.len() > 64 || build.program.starts_with('-') {
                return None;
            }
            let placeholder = if build.runtime == Runtime::Rust {
                "example-app"
            } else {
                "app"
            };
            file.swap(
                &format!("BINARY_NAME: {placeholder}\n"),
                &format!("BINARY_NAME: '{}'\n", build.program),
            );
        }
    }
    if let Some(command) = build.go_command.filter(|command| plain(command, "_-"))
        && build.runtime == Runtime::Go
    {
        file.swap(
            "-o \"$BINARY_NAME\" .\n",
            &format!("-o \"$BINARY_NAME\" ./cmd/{command}\n"),
        );
    }
    match build.project {
        Some(project) if !project.builds_a_frontend() => no_frontend(&mut file, build.runtime),
        Some(project) => frontend(&mut file, project),
        None => {}
    }
    Some(with_a_short_head(&file.0, language))
}

/// A text whose parts are changed. A part that is not there is a template that changed without this
/// file, and the tests of every kind of app say so.
struct Lines(String);

impl Lines {
    fn swap(&mut self, from: &str, to: &str) {
        debug_assert!(self.0.contains(from), "the template has no {from:?}");
        self.0 = self.0.replacen(from, to, 1);
    }

    /// Takes out one step with its comments. A blank line stands between two steps.
    fn without_step(&mut self, with: &str) {
        debug_assert!(self.0.contains(with), "the template has no step with {with:?}");
        let steps: Vec<&str> = self.0.split("\n\n").filter(|step| !step.contains(with)).collect();
        self.0 = steps.join("\n\n");
    }

    fn without_lines(&mut self, with: &[&str]) {
        let lines = self.0.split_inclusive('\n');
        self.0 = lines
            .filter(|line| !with.iter().any(|text| line.contains(text)))
            .collect();
    }
}

/// What the app asks for besides the extensions that every build has.
fn extensions(file: &mut Lines, project: Option<&Project>) {
    let php = project.and_then(|project| project.php.as_ref());
    let plain = |name: &&String| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    let asked: Vec<&str> = php
        .into_iter()
        .flat_map(|php| php.addable_extensions.iter().chain(&php.missing_extensions))
        .filter(plain)
        .map(String::as_str)
        .collect();
    if !asked.is_empty() {
        file.swap(
            EXTENSIONS_NOTE,
            "# What Sokmo installs on the server, then what this app asks for besides.",
        );
        file.swap(PHP_EXTENSIONS, &format!("{PHP_EXTENSIONS}, {}", asked.join(", ")));
    }
}

fn no_frontend(file: &mut Lines, runtime: Runtime) {
    file.without_step("- uses: actions/setup-node@");
    file.without_step("- name: Build frontend");
    file.without_lines(&["`build:ssr`", "NPM_BUILD_SCRIPT: build"]);
    // A PHP build looks for its files only when there is a vite.config.
    if runtime != Runtime::Php {
        file.without_lines(&[
            "test -f public/build/manifest.json",
            "No Vite manifest in public/build/",
        ]);
    }
}

fn frontend(file: &mut Lines, project: &Project) {
    let manager = project.package_manager.value.unwrap_or(PackageManager::Npm);
    let locked = project
        .assets
        .as_ref()
        .is_none_or(|assets| assets.lock_of(manager).is_some());
    let named = project
        .assets
        .as_ref()
        .and_then(|assets| assets.manager.as_ref())
        .is_some_and(|manager| manager.file == "package.json");
    let (before, cache, install) = match (manager, locked) {
        (PackageManager::Npm, true) => (String::new(), Some("npm"), "npm ci"),
        (PackageManager::Npm, false) => (String::new(), None, "npm install"),
        (PackageManager::Pnpm, _) => (
            if named {
                "            - uses: pnpm/action-setup@v6\n\n".to_owned()
            } else {
                "            - uses: pnpm/action-setup@v6
              with:
                  # package.json does not say which. Put the one that you use.
                  version: 10

"
                .to_owned()
            },
            locked.then_some("pnpm"),
            if locked {
                "pnpm install --frozen-lockfile"
            } else {
                "pnpm install --no-frozen-lockfile"
            },
        ),
        // Corepack brings the version that package.json names, so its cache is not known before.
        (PackageManager::Yarn, _) => (
            String::new(),
            (locked && !named).then_some("yarn"),
            match (named, locked) {
                (true, true) => {
                    "npm install --global corepack\n                  corepack enable\n                  yarn install --frozen-lockfile"
                }
                (true, false) => {
                    "npm install --global corepack\n                  corepack enable\n                  yarn install"
                }
                (false, true) => "yarn install --frozen-lockfile",
                (false, false) => "yarn install",
            },
        ),
        (PackageManager::Bun, locked) => (
            "            - uses: oven-sh/setup-bun@v2\n\n".to_owned(),
            None,
            if locked {
                "bun install --frozen-lockfile"
            } else {
                "bun install"
            },
        ),
    };
    let node = match project.node.file.as_deref() {
        // One place says the version: the build reads the same file.
        Some(known @ (".nvmrc" | ".node-version" | "package.json")) => format!("node-version-file: {known}"),
        _ => "node-version: 24".to_owned(),
    };
    let cache = match cache {
        Some(manager) => format!("cache: {manager}"),
        None => "package-manager-cache: false".to_owned(),
    };
    file.swap(
        SETUP_NODE,
        &format!(
            "{before}            - uses: actions/setup-node@v7\n              with:\n                  {node}\n                  {cache}\n\n"
        ),
    );
    file.swap(INSTALL, &format!("                  {install}\n"));
    if manager != PackageManager::Npm {
        let program = manager.name();
        file.swap(RUN, &format!("{program} run \"$NPM_BUILD_SCRIPT\""));
        file.swap(
            "Did npm run build write it?",
            &format!("Did {program} run build write it?"),
        );
    }
}

/// The head of a template explains it to somebody who copies it by hand. Here only what is still to
/// do is left: its last paragraph.
fn with_a_short_head(file: &str, language: &str) -> String {
    let (head, body) = file.split_once("name: Sokmo build\n").unwrap_or(("", file));
    let todo = head.rsplit("\n#\n").next().unwrap_or_default();
    format!(
        "# Builds this {language} app for Sokmo, which deploys each build that is ready.\n#\n{todo}name: Sokmo build\n{body}"
    )
}
