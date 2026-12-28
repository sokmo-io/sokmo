//! What an app is, read from the names and texts of a few of its files.
//!
//! [`recognise`] is pure: it gets files and gives answers. [`read`] gets the files, from any
//! [`Repository`]. A repository is written by strangers: nothing of it runs, and each text taken
//! from it is short and plain.

pub mod apps;
mod cargo_features;
mod constraint;
mod frontend;
pub mod node;
mod node_range;
mod other;
mod php;
mod read;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sokmo_engine::build::PackageManager;
use sokmo_engine::php::Day;
use sokmo_engine::protection::Check;

use crate::models::FoundFrontend;

pub use apps::Apps;
pub use frontend::read_frontend;
use other::other_app;
pub use php::{BUILT_IN, Php, Reason, accepted};
pub use read::{Entry, Found, Repository, TIME, read, read_again};

/// The files of one commit that Sokmo has looked at. Each path starts at the app's folder.
#[derive(Default)]
pub struct Files {
    /// Every name at the top; a folder ends with `/`.
    names: BTreeSet<String>,
    texts: BTreeMap<String, String>,
    /// Folders that were opened, and the names in them; a folder ends with `/`.
    folders: BTreeMap<String, Vec<String>>,
    /// What is there but could not be read: too large, not text, or too slow.
    unread: Vec<String>,
}

impl Files {
    fn has(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    pub fn text(&self, path: &str) -> Option<&str> {
        self.texts.get(path).map(String::as_str)
    }

    fn json(&self, path: &str) -> Option<Value> {
        serde_json::from_str(self.text(path)?).ok()
    }

    /// The folders in a folder that was opened.
    pub fn folders_in(&self, path: &str) -> Vec<String> {
        let names = self.folders.get(path).map(Vec::as_slice).unwrap_or_default();
        let folders = names.iter().filter_map(|name| name.strip_suffix('/'));
        folders.map(str::to_owned).collect()
    }

    fn holds_a_file(&self, folder: &str, ending: &str) -> bool {
        let names = self.folders.get(folder).map(Vec::as_slice).unwrap_or_default();
        names
            .iter()
            .any(|name| (name.ends_with(ending) && name != "mod.rs") || name.ends_with('/'))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Certainty {
    /// The file says so.
    Found,
    /// The file makes it likely.
    Guessed,
    NotFound,
}

/// One thing about the app, and the file that says it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Answer<T> {
    pub value: Option<T>,
    pub certainty: Certainty,
    pub file: Option<String>,
}

impl<T> Default for Answer<T> {
    fn default() -> Self {
        Self {
            value: None,
            certainty: Certainty::NotFound,
            file: None,
        }
    }
}

impl<T> Answer<T> {
    pub fn found(value: T, file: impl Into<String>) -> Self {
        Self {
            value: Some(value),
            certainty: Certainty::Found,
            file: Some(file.into()),
        }
    }

    pub fn guessed(value: T, file: impl Into<String>) -> Self {
        Self {
            certainty: Certainty::Guessed,
            ..Self::found(value, file)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    LaravelRust,
    LaravelGo,
    LaravelPhp,
}

/// A file that a Laravel app also has, without the line that makes it one.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Lacking {
    pub file: &'static str,
    pub needs: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Pages {
    Inertia,
    Livewire,
    /// Blade in PHP, HTML templates in Rust and Go.
    Views,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Library {
    React,
    Vue,
    Svelte,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Frontend {
    pub pages: Pages,
    pub library: Option<Library>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Database {
    Postgresql,
    Mysql,
    Mariadb,
    Sqlite,
    Sqlserver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Queue,
    Scheduler,
    Horizon,
    Octane,
    Reverb,
}

/// Something the app runs next to its web pages.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Running {
    pub feature: Feature,
    pub certainty: Certainty,
    pub file: String,
    /// Whether Sokmo runs it for a site today.
    pub supported: bool,
}

/// The names in the example environment file. A value is only ever checked for being empty.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Environment {
    pub file: &'static str,
    pub names: usize,
    /// Names that Laravel does not have and that have no value there: only a person knows them.
    pub asked: Vec<String>,
    /// How many more of those there are.
    pub more: usize,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Project {
    pub kind: Answer<Kind>,
    /// Without a `kind`: what is there instead.
    pub lacking: Vec<Lacking>,
    /// Without a `kind`: the app that it is, such as `nextjs`.
    pub other: Option<&'static str>,
    /// Without a `kind`: the language the files are in.
    pub looks_like: Option<&'static str>,
    pub laravel: Answer<String>,
    /// The main version of Laravel in a PHP app, when its files say which one it gets.
    pub laravel_major: Option<u32>,
    /// The Rust or Go version of the build. Without one, a build takes the newest.
    pub language: Answer<String>,
    pub php: Option<Php>,
    pub frontend: Answer<Frontend>,
    pub package_manager: Answer<PackageManager>,
    pub node: Answer<String>,
    /// What a build of the frontend has to know. `None` when there is a `package.json` that nobody can read.
    #[serde(skip)]
    pub assets: Option<FoundFrontend>,
    pub database: Answer<Database>,
    pub running: Vec<Running>,
    /// Pages that it has itself, although mostly scanners ask for them. Only [`read_again`] looks for them.
    #[serde(skip)]
    pub scanned: Vec<Check>,
    /// Its forms are made with Livewire.
    #[serde(skip)]
    pub livewire: bool,
    /// Whether a Rust app is built with Redis. `None` for every other app.
    pub built_with_redis: Option<bool>,
    /// What says that its code uses Redis itself, such as `laravel/horizon`.
    pub redis: Answer<String>,
    pub environment: Option<Environment>,
    pub unread: Vec<String>,
}

impl Project {
    /// Whether there is something to build with a package manager. An unread `package.json` counts.
    pub fn builds_a_frontend(&self) -> bool {
        self.package_manager.value.is_some() && self.assets.as_ref().is_none_or(|assets| assets.builds)
    }
}

const CARGO: &str = "Cargo.toml";
const CARGO_LOCK: &str = "Cargo.lock";
const GO: &str = "go.mod";
pub const COMPOSER: &str = "composer.json";
pub const COMPOSER_LOCK: &str = "composer.lock";
const PACKAGE: &str = "package.json";
pub const EXAMPLE: &str = ".env.example";
/// What Docker Compose reads, the first of them that is there.
const COMPOSE: [&str; 4] = [
    "compose.yaml",
    "compose.yml",
    "docker-compose.yaml",
    "docker-compose.yml",
];
const RUST_CRATE: &str = "laravel-rust";
const GO_MODULE: &str = "go.laravel.com";
const PHP_PACKAGE: &str = "laravel/framework";
/// Whoever asks for one of these uses Redis. The framework brings none of them by itself.
const PHP_REDIS: [&str; 3] = ["laravel/horizon", "predis/predis", "ext-redis"];
const GO_REDIS: &str = "github.com/redis/go-redis/v9";

/// Where the routes of an app stand, and what visitors get as a file.
const ROUTES: [&str; 4] = [
    "routes/web.php",
    "routes/auth.php",
    "src/routes/web.rs",
    "routes/web.go",
];
const PUBLIC: &str = "public";

fn names_livewire(text: &str) -> bool {
    text.contains("\"livewire/livewire\"")
}

/// The kinds of pages that the app may have itself. A file that could not be read may have any.
fn scanned(files: &Files) -> Vec<Check> {
    let kinds: [(Check, &[&str]); 2] = [
        (Check::Wordpress, &["wp-login", "wp-admin", "wp-includes", "xmlrpc"]),
        (Check::DatabaseTools, &["phpmyadmin", "adminer"]),
    ];
    let unread = ROUTES
        .iter()
        .any(|path| files.unread.iter().any(|unread| unread == path));
    let mut texts: Vec<String> = ROUTES
        .iter()
        .filter_map(|path| files.text(path))
        .map(str::to_ascii_lowercase)
        .collect();
    texts.extend(
        files
            .folders
            .get(PUBLIC)
            .into_iter()
            .flatten()
            .map(|name| name.to_ascii_lowercase()),
    );
    kinds
        .into_iter()
        .filter(|(_, words)| unread || texts.iter().any(|text| words.iter().any(|word| text.contains(word))))
        .map(|(kind, _)| kind)
        .collect()
}

/// Says what the app in these files is. `today` decides which PHP versions are still supported.
pub fn recognise(files: &Files, today: Day) -> Project {
    let mut project = Project {
        unread: files.unread.clone(),
        scanned: scanned(files),
        livewire: files.text(COMPOSER).is_some_and(names_livewire)
            || files.text(COMPOSER_LOCK).is_some_and(names_livewire),
        ..Project::default()
    };
    let package = files.json(PACKAGE);
    let manifest = files.text(CARGO).and_then(crate::support::toml::read);
    let cargo = manifest.as_ref().and_then(|cargo| laravel_crate(cargo).cloned());
    let composer = files.json(COMPOSER);

    if let Some(laravel) = cargo {
        project.kind = Answer::found(Kind::LaravelRust, CARGO);
        project.laravel = rust_laravel(files, &laravel);
        project.language = rust_version(files);
        project.database = rust_database(files, &laravel);
        project.built_with_redis = manifest.as_ref().and_then(cargo_features::built_with_redis);
        if project.built_with_redis == Some(true) {
            project.redis = Answer::found("redis".into(), CARGO);
        }
        rust_running(files, &laravel, &mut project.running);
    } else if let Some(version) = files.text(GO).and_then(|text| go_requires(text, GO_MODULE)) {
        project.kind = Answer::found(Kind::LaravelGo, GO);
        project.laravel = short(version.trim_start_matches('v'))
            .map(|version| Answer::found(version, GO))
            .unwrap_or_default();
        project.language = go_version(files.text(GO).unwrap_or_default());
        go_running(files, &mut project.running);
        project.redis = files
            .text(GO)
            .and_then(|text| go_requires(text, GO_REDIS))
            .map(|_| Answer::found(GO_REDIS.to_owned(), GO))
            .unwrap_or_default();
    } else if let Some(composer) = composer.as_ref().filter(|json| php::requires(json, PHP_PACKAGE)) {
        project.kind = Answer::found(Kind::LaravelPhp, COMPOSER);
        php::describe(files, composer, today, &mut project);
        project.redis = PHP_REDIS
            .into_iter()
            .find(|package| php::requires(composer, package))
            .map(|package| Answer::found(package.to_owned(), COMPOSER))
            .unwrap_or_default();
    } else {
        for (file, needs) in [(COMPOSER, PHP_PACKAGE), (CARGO, RUST_CRATE), (GO, GO_MODULE)] {
            // A file that is there but unread says nothing about the app.
            if files.text(file).is_some() {
                project.lacking.push(Lacking { file, needs });
            }
        }
        project.other = other_app(files);
        project.looks_like = looks_like(files);
        return project;
    }

    let php = project.php.is_some();
    if !php && files.has(PACKAGE) {
        let library = package.as_ref().and_then(inertia_library);
        project.frontend = match library {
            Some(library) => Answer::found(
                Frontend {
                    pages: Pages::Inertia,
                    library: Some(library),
                },
                PACKAGE,
            ),
            None if package.is_some() => Answer::guessed(
                Frontend {
                    pages: Pages::Views,
                    library: package.as_ref().and_then(library_of),
                },
                PACKAGE,
            ),
            None => Answer::default(),
        };
    }
    project.package_manager = package_manager(files, package.as_ref());
    project.node = node(files, package.as_ref());
    project.assets = frontend::found(files);
    if project.database.value.is_none() {
        project.database = likely_database(files);
    }
    if let Some(example) = files.text(EXAMPLE) {
        // A worker for an app that puts its jobs on a queue, when no other file shows the jobs.
        let queue = value_of(example, "QUEUE_CONNECTION").is_some_and(|value| !matches!(value, "" | "sync" | "null"));
        let known = |running: &Running| matches!(running.feature, Feature::Queue | Feature::Horizon);
        if queue && !project.running.iter().any(known) {
            project
                .running
                .insert(0, run(Feature::Queue, Certainty::Guessed, EXAMPLE));
        }
        project.environment = Some(environment(example));
    }
    project
}

fn run(feature: Feature, certainty: Certainty, file: impl Into<String>) -> Running {
    Running {
        feature,
        certainty,
        file: file.into(),
        supported: matches!(feature, Feature::Queue | Feature::Scheduler | Feature::Horizon),
    }
}

/// A version, a range or a name from a repository: one short line of plain characters, or nothing.
fn short(text: &str) -> Option<String> {
    plain_line(text, 64)
}

fn plain_line(text: &str, longest: usize) -> Option<String> {
    let text = text.trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || " .-+_/^~<>=|*!,@:".contains(c);
    (!text.is_empty() && text.len() <= longest && text.chars().all(plain)).then(|| text.to_owned())
}

/// Whether the name of a file or folder is only a name, and no sentence: text for an assistant has no other names
/// from a repository in it. Real paths that are longer than this have not been seen.
pub fn plain_name(name: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"._-/@+".contains(&byte);
    (1..=100).contains(&name.len()) && name.bytes().all(plain)
}

/// `laravel-rust` as the app depends on it, under any name.
fn laravel_crate(cargo: &toml::Table) -> Option<&toml::Value> {
    let workspace = cargo
        .get("workspace")
        .and_then(|workspace| workspace.get("dependencies"));
    let tables = [workspace, cargo.get("dependencies")];
    tables.into_iter().flatten().find_map(|table| {
        table.as_table()?.iter().find_map(|(name, value)| {
            let package = value.get("package").and_then(toml::Value::as_str).unwrap_or(name);
            (package == RUST_CRATE).then_some(value)
        })
    })
}

fn rust_laravel(files: &Files, laravel: &toml::Value) -> Answer<String> {
    let locked = files.text(CARGO_LOCK).and_then(|lock| {
        let mut lines = lock.lines().skip_while(|line| *line != "name = \"laravel-rust\"");
        lines.next()?;
        short(lines.next()?.strip_prefix("version = \"")?.strip_suffix('"')?)
    });
    if let Some(version) = locked {
        return Answer::found(version, CARGO_LOCK);
    }
    let asked = laravel.as_str().or_else(|| laravel.get("version")?.as_str());
    asked
        .and_then(short)
        .map(|version| Answer::guessed(version, CARGO))
        .unwrap_or_default()
}

fn rust_version(files: &Files) -> Answer<String> {
    for file in ["rust-toolchain.toml", "rust-toolchain"] {
        let Some(text) = files.text(file) else { continue };
        let channel = match crate::support::toml::read(text) {
            Some(table) => table
                .get("toolchain")
                .and_then(|toolchain| toolchain.get("channel")?.as_str())
                .and_then(short),
            // The old form of the file is the version alone.
            None => short(text),
        };
        if let Some(channel) = channel {
            return Answer::found(channel, file);
        }
    }
    Answer::default()
}

fn features(laravel: &toml::Value) -> Vec<&str> {
    let list = laravel.get("features").and_then(toml::Value::as_array);
    list.into_iter().flatten().filter_map(toml::Value::as_str).collect()
}

/// A binary holds only the drivers it was built with. With several, the file does not say which. The one for
/// MySQL talks to MariaDB too.
fn rust_database(files: &Files, laravel: &toml::Value) -> Answer<Database> {
    let built: Vec<Database> = features(laravel)
        .into_iter()
        .filter_map(|feature| database(feature.strip_prefix("database-")?))
        .collect();
    match built[..] {
        [Database::Mysql] => Some(likely_database(files))
            .filter(|likely| likely.value == Some(Database::Mariadb))
            .unwrap_or_else(|| Answer::found(Database::Mysql, CARGO)),
        [only] => Answer::found(only, CARGO),
        _ => Answer::default(),
    }
}

fn rust_running(files: &Files, laravel: &toml::Value, running: &mut Vec<Running>) {
    if files.holds_a_file("src/jobs", ".rs") {
        running.push(run(Feature::Queue, Certainty::Found, "src/jobs"));
    }
    let schedule = "src/console/mod.rs";
    if files.text(schedule).is_some_and(|text| {
        code(text).any(|line| {
            [".command(", ".call(", ".job(", ".exec("]
                .iter()
                .any(|task| line.contains(task))
        })
    }) {
        running.push(run(Feature::Scheduler, Certainty::Found, schedule));
    }
    if features(laravel).contains(&"reverb") {
        running.push(run(Feature::Reverb, Certainty::Found, CARGO));
    }
}

/// The version of a module that `go.mod` asks for itself, not through another module.
fn go_requires<'a>(text: &'a str, module: &str) -> Option<&'a str> {
    let mut block = false;
    text.lines().find_map(|line| {
        let (line, comment) = line.split_once("//").unwrap_or((line, ""));
        let line = line.trim();
        if line.starts_with("require") && line.ends_with('(') {
            block = true;
            return None;
        }
        if line == ")" {
            block = false;
        }
        let entry = if block { line } else { line.strip_prefix("require ")? };
        let mut words = entry.split_whitespace();
        (words.next()? == module && comment.trim() != "indirect").then(|| words.next())?
    })
}

fn go_version(text: &str) -> Answer<String> {
    let line = |name: &str| {
        text.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next()? == name).then(|| words.next())?
        })
    };
    let toolchain = line("toolchain").and_then(|version| version.strip_prefix("go"));
    toolchain
        .or_else(|| line("go"))
        .and_then(short)
        .map(|version| Answer::found(version, GO))
        .unwrap_or_default()
}

fn go_running(files: &Files, running: &mut Vec<Running>) {
    // The folder starts with a list of jobs, `jobs.go`, that is empty.
    let jobs = files.folders.get("jobs").map(Vec::as_slice).unwrap_or_default();
    if jobs
        .iter()
        .any(|name| name.ends_with(".go") && !name.ends_with("_test.go") && name != "jobs.go")
    {
        running.push(run(Feature::Queue, Certainty::Found, "jobs"));
    }
    let schedule = "commands/schedule.go";
    if files.text(schedule).is_some_and(|text| {
        code(text).any(|line| {
            [".Command(", ".Call(", ".Job(", ".Exec(", ".Shell("]
                .iter()
                .any(|task| line.contains(task))
        })
    }) {
        running.push(run(Feature::Scheduler, Certainty::Found, schedule));
    }
}

/// The lines that are not comments.
fn code(text: &str) -> impl Iterator<Item = &str> {
    let mut comment = false;
    text.lines().map(str::trim).filter(move |line| {
        let starts = line.starts_with("/*");
        let hidden = comment || starts || line.starts_with("//") || (line.starts_with('#') && !line.starts_with("#["));
        if comment || starts {
            comment = !line.contains("*/");
        }
        !hidden
    })
}

fn asks_for(package: &Value, name: &str) -> bool {
    ["dependencies", "devDependencies"]
        .iter()
        .any(|list| package[*list].get(name).is_some())
}

fn inertia_library(package: &Value) -> Option<Library> {
    let adapters = [
        ("@inertiajs/react", Library::React),
        ("@inertiajs/vue3", Library::Vue),
        ("@inertiajs/svelte", Library::Svelte),
    ];
    first_asked_for(package, adapters)
}

/// The adapter of Inertia says it best, and an app can have only that.
fn library_of(package: &Value) -> Option<Library> {
    let libraries = [
        ("react", Library::React),
        ("vue", Library::Vue),
        ("svelte", Library::Svelte),
    ];
    inertia_library(package).or_else(|| first_asked_for(package, libraries))
}

fn first_asked_for(package: &Value, names: [(&str, Library); 3]) -> Option<Library> {
    names
        .into_iter()
        .find_map(|(name, library)| asks_for(package, name).then_some(library))
}

const LOCKS: [(&str, PackageManager); 6] = [
    ("package-lock.json", PackageManager::Npm),
    ("npm-shrinkwrap.json", PackageManager::Npm),
    ("pnpm-lock.yaml", PackageManager::Pnpm),
    ("yarn.lock", PackageManager::Yarn),
    ("bun.lock", PackageManager::Bun),
    ("bun.lockb", PackageManager::Bun),
];

fn package_manager(files: &Files, package: Option<&Value>) -> Answer<PackageManager> {
    use PackageManager::{Bun, Npm, Pnpm, Yarn};
    if !files.has(PACKAGE) {
        return Answer::default();
    }
    let named = package.and_then(|json| json["packageManager"].as_str());
    let named = named.and_then(|text| match text.split('@').next()? {
        "npm" => Some(Npm),
        "pnpm" => Some(Pnpm),
        "yarn" => Some(Yarn),
        "bun" => Some(Bun),
        _ => None,
    });
    if let Some(manager) = named {
        return Answer::found(manager, PACKAGE);
    }
    let locks: Vec<(&str, PackageManager)> = LOCKS.into_iter().filter(|(file, _)| files.has(file)).collect();
    match locks[..] {
        [] => Answer::guessed(Npm, PACKAGE),
        [(file, manager), ref others @ ..] if others.iter().all(|(_, other)| *other == manager) => {
            Answer::found(manager, file)
        }
        // Two lock files: one of them is old, and nothing says which.
        [(file, manager), ..] => Answer::guessed(manager, file),
    }
}

/// The files that ask for a Node.js, with their words as they are. The first one that can be read counts.
fn node_words<'a>(files: &'a Files, package: Option<&'a Value>) -> impl Iterator<Item = (&'static str, &'a str)> {
    let own = [".nvmrc", ".node-version"].into_iter();
    let own = own.filter_map(|file| Some((file, files.text(file)?)));
    let engines = package.and_then(|json| json["engines"]["node"].as_str());
    own.chain(engines.map(|words| (PACKAGE, words)))
        .filter(|(_, words)| !words.trim().is_empty())
}

fn node(files: &Files, package: Option<&Value>) -> Answer<String> {
    let read = |(file, words)| Some((file, plain_line(words, node::LONGEST)?));
    match node_words(files, package).find_map(read) {
        Some((PACKAGE, version)) => Answer::found(version, PACKAGE),
        Some((file, version)) => Answer::found(version.trim_start_matches('v').to_owned(), file),
        None => Answer::default(),
    }
}

fn database(name: &str) -> Option<Database> {
    Some(match name {
        "pgsql" | "postgres" | "postgresql" => Database::Postgresql,
        "mysql" => Database::Mysql,
        "mariadb" => Database::Mariadb,
        "sqlite" => Database::Sqlite,
        "sqlsrv" | "sqlserver" => Database::Sqlserver,
        _ => return None,
    })
}

/// An example is not what the app runs on, so this is a guess.
fn example_database(example: &str) -> Answer<Database> {
    let url = || {
        ["DATABASE_URL", "DB_URL"]
            .iter()
            .find_map(|name| value_of(example, name)?.split_once(':'))
    };
    value_of(example, "DB_CONNECTION")
        .and_then(database)
        .or_else(|| database(url()?.0))
        .map(|kind| Answer::guessed(kind, EXAMPLE))
        .unwrap_or_default()
}

/// From the files for a developer's own computer. SQLite in the example is only what every new Laravel app
/// starts with, and `mysql` there is also how an app connects to MariaDB.
fn likely_database(files: &Files) -> Answer<Database> {
    let example = files.text(EXAMPLE).map(example_database).unwrap_or_default();
    let compose = compose_database(files);
    match (example.value, compose.value) {
        (None | Some(Database::Sqlite), Some(_)) | (Some(Database::Mysql), Some(Database::Mariadb)) => compose,
        _ => example,
    }
}

/// The database that Docker Compose starts for the app. Two different ones say nothing.
fn compose_database(files: &Files) -> Answer<Database> {
    let Some((file, text)) = COMPOSE.iter().find_map(|file| Some((*file, files.text(file)?))) else {
        return Answer::default();
    };
    let mut kinds: Vec<Database> = text.lines().filter_map(|line| image_database(line.trim())).collect();
    kinds.dedup();
    match kinds[..] {
        [only] => Answer::guessed(only, file),
        _ => Answer::default(),
    }
}

/// `image: 'mariadb:12'`, with or without the name of a registry before it.
fn image_database(line: &str) -> Option<Database> {
    let image = line.strip_prefix("image:")?.split(" #").next()?;
    let image = image.trim().trim_matches(['"', '\'']);
    let name = image.rsplit('/').next()?.split([':', '@']).next()?;
    match name {
        "mysql-server" => Some(Database::Mysql),
        "postgis" | "pgvector" => Some(Database::Postgresql),
        "mysql" | "mariadb" | "postgres" | "postgresql" => database(name),
        _ => None,
    }
}

/// The names and values of an example file. A value in quotes can go over several lines, and no line of it is a
/// name. When nobody can tell where a value ends, the list ends before it.
fn assignments(example: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let mut rest = example.trim_start_matches('\u{feff}');
    while !rest.is_empty() {
        let (line, after) = first_line(rest);
        let name = match line.split_once('=') {
            Some((name, _)) if !name.trim_start().starts_with('#') => name,
            _ => {
                rest = after;
                continue;
            }
        };
        let Some((value, after)) = value_at(&rest[name.len() + 1..]) else {
            break;
        };
        rest = after;
        let name = name.trim();
        let name = name.strip_prefix("export ").unwrap_or(name).trim();
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if !name.is_empty() && name.len() <= LONGEST_NAME && name.chars().all(plain) {
            found.push((name, value));
        }
    }
    found
}

/// As long as the form for one key takes it.
const LONGEST_NAME: usize = 128;
const QUOTES: [char; 3] = ['"', '\'', '`'];

fn first_line(text: &str) -> (&str, &str) {
    text.split_once('\n').unwrap_or((text, ""))
}

/// The value at the start of a text, and the lines after it.
fn value_at(text: &str) -> Option<(&str, &str)> {
    let (line, after) = first_line(text);
    let start = text.trim_start_matches([' ', '\t']);
    if let Some(quote) = start.chars().next().filter(|first| QUOTES.contains(first)) {
        let inside = &start[1..];
        let end = closing(inside, quote)?;
        let (behind, after) = first_line(&inside[end + 1..]);
        // Another quote behind it: the one that closed may be a part of the value.
        let sure = behind.trim_start().starts_with('#') || !behind.contains(QUOTES);
        return sure.then_some((&inside[..end], after));
    }
    if line.contains("-----BEGIN ") {
        let (_, end) = text.split_once("-----END ")?;
        return Some((line, first_line(end).1));
    }
    Some((line.split(" #").next().unwrap_or_default().trim(), after))
}

/// Where the quote closes. Only in double quotes a backslash keeps the next letter from doing so.
fn closing(inside: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (at, letter) in inside.char_indices() {
        if escaped {
            escaped = false;
        } else if letter == quote {
            return Some(at);
        } else {
            escaped = letter == '\\' && quote == '"';
        }
    }
    None
}

fn value_of<'a>(example: &'a str, wanted: &str) -> Option<&'a str> {
    let mut found = assignments(example).into_iter();
    found.find_map(|(name, value)| (name == wanted).then_some(value))
}

/// The beginnings of the names that Laravel's own example file has, in all three languages.
const LARAVELS_OWN: [&str; 24] = [
    "APP_",
    "AWS_",
    "BCRYPT_",
    "BROADCAST_",
    "CACHE_",
    "DATABASE_URL",
    "DB_",
    "FILESYSTEM_",
    "INERTIA_",
    "LOG_",
    "MAIL_",
    "MEMCACHED_",
    "OTEL_",
    "PHP_CLI_",
    "QUEUE_",
    "REDIS_",
    "RESEND_",
    "REVERB_",
    "SESSION_",
    "SLACK_",
    "SMS_",
    "SQS_",
    "TELNYX_",
    "VITE_",
];

/// How many names the page lists before it counts the rest.
const NAMES: usize = 12;

/// Every name in an example file that Laravel does not have and that has no value there, as in
/// [`Environment::asked`].
pub fn asked_in(example: &str) -> Vec<String> {
    let found = assignments(example);
    // The last value of a name counts, as in a pasted `.env`.
    let last: BTreeMap<_, _> = found.iter().copied().collect();
    let mut seen = BTreeSet::new();
    found
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| seen.insert(*name))
        .filter(|name| !LARAVELS_OWN.iter().any(|start| name.starts_with(start)) && matches!(last[name], "" | "null"))
        .map(str::to_owned)
        .collect()
}

fn environment(example: &str) -> Environment {
    let names: BTreeSet<_> = assignments(example).into_iter().map(|(name, _)| name).collect();
    let mut asked = asked_in(example);
    let more = asked.len().saturating_sub(NAMES);
    asked.truncate(NAMES);
    Environment {
        file: EXAMPLE,
        names: names.len(),
        asked,
        more,
    }
}

fn looks_like(files: &Files) -> Option<&'static str> {
    [
        (COMPOSER, "PHP"),
        (CARGO, "Rust"),
        (GO, "Go"),
        ("pyproject.toml", "Python"),
        ("requirements.txt", "Python"),
        ("Gemfile", "Ruby"),
        ("pom.xml", "Java"),
        ("mix.exs", "Elixir"),
        (PACKAGE, "JavaScript"),
        ("index.php", "PHP"),
        ("index.html", "HTML"),
    ]
    .into_iter()
    .find_map(|(file, language)| files.has(file).then_some(language))
}
