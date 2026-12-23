use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;
use sokmo_engine::php::{Day, PhpDates, PhpState, PhpVersion};

use super::constraint::allows;
use super::{
    Answer, COMPOSER, COMPOSER_LOCK, Certainty, Feature, Files, Frontend, PACKAGE, PHP_PACKAGE, Pages, Project, code,
    inertia_library, library_of, run, short,
};

/// One PHP version that Sokmo installs, for this app.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub version: PhpVersion,
    pub state: PhpState,
    #[serde(flatten)]
    pub dates: PhpDates,
    /// Whether the app and all its packages accept it.
    pub allowed: bool,
    /// The package that does not. `None` when `composer.json` itself does not.
    pub blocked_by: Option<String>,
}

/// Why no newer version is suggested.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// It is the one Sokmo suggests for every new site.
    Newest,
    /// `composer.json` accepts nothing newer.
    App,
    /// A package accepts nothing newer.
    Package,
    /// `composer.json` says which one the app is built for, in `config.platform.php`.
    Platform,
    /// The app needs a version so new that some extensions may not support it.
    Only,
    /// The app does not say which versions it accepts.
    Unknown,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Php {
    /// What `composer.json` asks for, such as `^8.3`.
    pub asked: Answer<String>,
    /// The newest first.
    pub choices: Vec<Choice>,
    /// `None` when Sokmo has no version that the app accepts.
    pub suggested: Option<PhpVersion>,
    pub reason: Reason,
    /// With `Reason::Package`: its name.
    pub package: Option<String>,
    /// Extensions the app needs that Sokmo does not install, without `ext-`.
    pub missing_extensions: Vec<String>,
}

pub fn requires(composer: &Value, package: &str) -> bool {
    composer["require"].get(package).is_some()
}

fn locked(lock: Option<&Value>) -> &[Value] {
    lock.and_then(|lock| lock["packages"].as_array())
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// Which versions an app accepts, from its `composer.json` and `composer.lock` alone.
pub fn accepted(composer: &str, lock: Option<&str>, today: Day) -> Option<Php> {
    let composer: Value = serde_json::from_str(composer).ok()?;
    let lock: Option<Value> = lock.and_then(|lock| serde_json::from_str(lock).ok());
    Some(php(&composer, locked(lock.as_ref()), today))
}

pub fn describe(files: &Files, composer: &Value, today: Day, project: &mut Project) {
    let lock = files.json(COMPOSER_LOCK);
    let packages = locked(lock.as_ref());
    let version = |name: &str| {
        let package = packages.iter().find(|package| package["name"] == name)?;
        short(package["version"].as_str()?.trim_start_matches('v'))
    };
    project.laravel = match version(PHP_PACKAGE) {
        Some(version) => Answer::found(version, COMPOSER_LOCK),
        None => composer["require"][PHP_PACKAGE]
            .as_str()
            .and_then(short)
            .map(|asked| Answer::guessed(asked, COMPOSER))
            .unwrap_or_default(),
    };
    project.php = Some(php(composer, packages, today));
    project.frontend = frontend(files, composer);

    for (package, feature) in [
        ("laravel/horizon", Feature::Horizon),
        ("laravel/octane", Feature::Octane),
        ("laravel/reverb", Feature::Reverb),
    ] {
        if requires(composer, package) {
            project.running.push(run(feature, Certainty::Found, COMPOSER));
        }
    }
    if files.holds_a_file("app/Jobs", ".php") && !requires(composer, "laravel/horizon") {
        project
            .running
            .insert(0, run(Feature::Queue, Certainty::Found, "app/Jobs"));
    }
    let schedule = [
        ("routes/console.php", "Schedule::"),
        ("bootstrap/app.php", "->withSchedule("),
        ("app/Console/Kernel.php", "$schedule->"),
    ]
    .into_iter()
    .find(|(file, task)| {
        files
            .text(file)
            .is_some_and(|text| code(text).any(|line| line.contains(task)))
    });
    if let Some((file, _)) = schedule {
        project.running.push(run(Feature::Scheduler, Certainty::Found, file));
    }
}

fn frontend(files: &Files, composer: &Value) -> Answer<Frontend> {
    let package = files.json(PACKAGE);
    let library = package
        .as_ref()
        .and_then(|json| inertia_library(json).or_else(|| library_of(json)));
    let page = |pages| Frontend { pages, library };
    if requires(composer, "inertiajs/inertia-laravel") {
        return Answer::found(page(Pages::Inertia), COMPOSER);
    }
    if [
        "livewire/livewire",
        "livewire/flux",
        "livewire/volt",
        "filament/filament",
    ]
    .iter()
    .any(|name| requires(composer, name))
    {
        return Answer::found(page(Pages::Livewire), COMPOSER);
    }
    // Every Laravel app can render Blade, so without the others it is likely, not certain.
    Answer::guessed(page(Pages::Views), COMPOSER)
}

fn php(composer: &Value, packages: &[Value], today: Day) -> Php {
    let asked = composer["require"]["php"].as_str();
    let accepts = |constraint: &str, version: PhpVersion| {
        let (major, minor) = version.as_str().split_once('.')?;
        allows(constraint, major.parse().ok()?, minor.parse().ok()?)
    };
    // Composer chose the packages for this version, so an older PHP refuses to start the app.
    let pinned = composer["config"]["platform"]["php"].as_str().and_then(|pin| {
        let mut parts = pin.trim().split('.');
        format!("{}.{}", parts.next()?, parts.next()?)
            .parse::<PhpVersion>()
            .ok()
    });
    let app = |version: PhpVersion| match asked.and_then(|asked| accepts(asked, version)) {
        _ if pinned.is_some_and(|pinned| version < pinned) => Some(false),
        accepted => accepted,
    };
    let blocking = |version| {
        packages.iter().find(|package| {
            let asked = package["require"]["php"].as_str();
            asked.and_then(|asked| accepts(asked, version)) == Some(false)
        })
    };
    let choices: Vec<Choice> = PhpVersion::ALL
        .into_iter()
        .rev()
        .map(|version| {
            let accepted = app(version) != Some(false);
            let package = blocking(version).filter(|_| accepted);
            Choice {
                version,
                state: version.state(today),
                dates: version.dates(),
                allowed: accepted && package.is_none(),
                blocked_by: package.map(|package| {
                    let name = package["name"].as_str().and_then(short);
                    name.unwrap_or_else(|| "A package".into())
                }),
            }
        })
        .collect();
    let usable = |choice: &&Choice| choice.allowed && choice.state != PhpState::Ended;
    let up_to = choices
        .iter()
        .filter(usable)
        .find(|choice| choice.version <= PhpVersion::SUGGESTED);
    let platform = choices
        .iter()
        .filter(usable)
        .find(|choice| Some(choice.version) == pinned);
    // Above the suggested one, the oldest is the best supported.
    let suggested = platform
        .or(up_to)
        .or_else(|| choices.iter().rfind(usable))
        .map(|choice| choice.version);
    let mut package = None;
    let reason = match suggested {
        Some(_) if platform.is_some() => Reason::Platform,
        Some(version) if version > PhpVersion::SUGGESTED => Reason::Only,
        Some(PhpVersion::SUGGESTED) if app(PhpVersion::SUGGESTED).is_none() => Reason::Unknown,
        Some(PhpVersion::SUGGESTED) => Reason::Newest,
        _ if app(PhpVersion::SUGGESTED) == Some(false) => Reason::App,
        _ => {
            package = blocking(PhpVersion::SUGGESTED).and_then(|package| short(package["name"].as_str()?));
            Reason::Package
        }
    };
    Php {
        asked: asked
            .and_then(short)
            .map(|asked| Answer::found(asked, COMPOSER))
            .unwrap_or_default(),
        choices,
        suggested,
        reason,
        package,
        missing_extensions: missing_extensions(composer, packages),
    }
}

/// What PHP and the packages that Sokmo installs bring, as Composer names them.
const EXTENSIONS: [&str; 57] = [
    "bcmath",
    "calendar",
    "ctype",
    "curl",
    "date",
    "dom",
    "exif",
    "ffi",
    "fileinfo",
    "filter",
    "ftp",
    "gd",
    "gettext",
    "hash",
    "iconv",
    "igbinary",
    "intl",
    "json",
    "lexbor",
    "libxml",
    "mbstring",
    "mysqli",
    "mysqlnd",
    "opcache",
    "openssl",
    "pcntl",
    "pcre",
    "pdo",
    "pdo_mysql",
    "pdo_pgsql",
    "pdo_sqlite",
    "pgsql",
    "phar",
    "posix",
    "random",
    "readline",
    "redis",
    "reflection",
    "session",
    "shmop",
    "simplexml",
    "sockets",
    "sodium",
    "spl",
    "sqlite3",
    "standard",
    "sysvmsg",
    "sysvsem",
    "sysvshm",
    "tokenizer",
    "uri",
    "xml",
    "xmlreader",
    "xmlwriter",
    "xsl",
    "zip",
    "zlib",
];

fn missing_extensions(composer: &Value, packages: &[Value]) -> Vec<String> {
    let names = |list: &str| -> BTreeSet<String> {
        std::iter::once(composer)
            .chain(packages)
            .filter_map(|package| package[list].as_object())
            .flat_map(|list| list.keys())
            .filter_map(|name| Some(name.to_ascii_lowercase().strip_prefix("ext-")?.replace(' ', "-")))
            .collect()
    };
    // A polyfill stands in for an extension.
    let (provided, replaced) = (names("provide"), names("replace"));
    let given = |name: &String| provided.contains(name) || replaced.contains(name);
    let plain = |name: &String| {
        let normal = name.strip_prefix("zend-").unwrap_or(name);
        !EXTENSIONS.contains(&normal)
    };
    names("require")
        .into_iter()
        .filter(|name| plain(name) && !given(name))
        .filter_map(|name| short(&name))
        .take(8)
        .collect()
}
