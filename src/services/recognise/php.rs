use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;
use sokmo_engine::php::extensions::{Extension, ExtensionKind};
use sokmo_engine::php::{Day, PhpDates, PhpState, PhpVersion};

use super::constraint::allows;
use super::{
    Answer, COMPOSER, COMPOSER_LOCK, Certainty, Feature, Files, Frontend, PACKAGE, PHP_PACKAGE, Pages, Project, code,
    library_of, run, short,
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
    /// Extensions the app needs that a person can add to the site, without `ext-`.
    pub addable_extensions: Vec<String>,
    /// Extensions the app needs that Sokmo does not offer.
    pub missing_extensions: Vec<String>,
    /// Every extension that the app asks for. The create page has no use for it.
    #[serde(skip)]
    pub extensions: Vec<NeededExtension>,
    /// Whether there was a `composer.lock` with packages.
    #[serde(skip)]
    pub locked: bool,
}

/// A PHP extension that an app asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NeededExtension {
    /// Without `ext-`.
    pub name: String,
    /// The first few that ask for it, the app itself as `composer.json`.
    pub by: Vec<String>,
    /// How many others ask for it.
    pub more: usize,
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

/// The main version that `11.4.2`, `^10.0` or `>=10.1 <12` begins with. With only an upper end, such as
/// `<11.0`, it is the newest one below that. Of several ranges Composer takes the newest.
fn main_version(asked: &str) -> Option<u32> {
    let lowest = |mut range: &str| {
        let mut below: Option<u32> = None;
        loop {
            range = range.trim_start_matches([' ', ',']);
            let version = range.trim_start_matches(['<', '>', '=', '!', '^', '~']);
            let sign = &range[..range.len() - version.len()];
            let version = version.trim_start();
            let end = version.find([' ', ',']).unwrap_or(version.len());
            if end == 0 {
                return below;
            }
            // `<11.0.0-dev` and `<11.0@beta` end at the same main version as `<11.0`.
            let number = version[..end].split(['-', '@']).next().unwrap_or_default();
            let mut parts = number.trim_start_matches('v').split('.');
            let major: Option<u32> = parts.next().and_then(|major| major.parse().ok());
            match (sign, major) {
                (_, None) => {}
                ("<" | "<=", Some(major)) => {
                    let none_of_it = sign == "<" && parts.all(|part| part == "0");
                    let newest = major.checked_sub(none_of_it.into())?;
                    below = Some(below.map_or(newest, |below| below.min(newest)));
                }
                ("!=" | "<>", _) => {}
                (_, major) => return major,
            }
            range = &version[end..];
        }
    };
    let ranges = asked.split('|').filter(|range| !range.trim().is_empty());
    ranges.map(lowest).collect::<Option<Vec<u32>>>()?.into_iter().max()
}

impl Project {
    /// The major version of Laravel that a release runs. `composer.json` alone only gives a range.
    pub fn locked_laravel_major(&self) -> Option<u32> {
        let locked = self.laravel.file.as_deref() == Some(COMPOSER_LOCK);
        self.laravel_major.filter(|_| locked)
    }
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
    project.laravel_major = project.laravel.value.as_deref().and_then(main_version);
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
    let library = package.as_ref().and_then(library_of);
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
    let extensions = extensions(composer, packages);
    let (addable_extensions, missing_extensions) = missing(&extensions);
    Php {
        asked: asked
            .and_then(short)
            .map(|asked| Answer::found(asked, COMPOSER))
            .unwrap_or_default(),
        choices,
        suggested,
        reason,
        package,
        addable_extensions,
        missing_extensions,
        extensions,
        locked: !packages.is_empty(),
    }
}

/// What PHP itself brings, as Composer names it.
pub const BUILT_IN: [&str; 35] = [
    "calendar",
    "ctype",
    "date",
    "exif",
    "ffi",
    "fileinfo",
    "filter",
    "ftp",
    "gettext",
    "hash",
    "iconv",
    "json",
    "lexbor",
    "libxml",
    "openssl",
    "pcntl",
    "pcre",
    "pdo",
    "phar",
    "posix",
    "random",
    "readline",
    "reflection",
    "session",
    "shmop",
    "sockets",
    "sodium",
    "spl",
    "standard",
    "sysvmsg",
    "sysvsem",
    "sysvshm",
    "tokenizer",
    "uri",
    "zlib",
];

/// How many packages are named for one extension, and how many extensions of one app are kept.
const NAMED: usize = 3;
const MOST: usize = 60;

/// The extensions that the app and its packages ask for, by name.
fn extensions(composer: &Value, packages: &[Value]) -> Vec<NeededExtension> {
    let names = |package: &Value, list: &str| -> Vec<String> {
        let list = package[list].as_object();
        list.into_iter()
            .flat_map(|list| list.keys())
            .filter_map(|name| Some(name.to_ascii_lowercase().strip_prefix("ext-")?.replace(' ', "-")))
            .collect()
    };
    let all = || std::iter::once(composer).chain(packages);
    // A polyfill stands in for an extension.
    let given: BTreeSet<String> = all()
        .flat_map(|package| ["provide", "replace"].into_iter().flat_map(|list| names(package, list)))
        .collect();
    let mut needed: BTreeMap<String, NeededExtension> = BTreeMap::new();
    for (at, package) in all().enumerate() {
        let who = match at {
            0 => Some(COMPOSER.to_owned()),
            _ => package["name"].as_str().and_then(short),
        };
        for name in names(package, "require") {
            if given.contains(&name) || short(&name).is_none() {
                continue;
            }
            let extension = needed.entry(name.clone()).or_insert_with(|| NeededExtension {
                name,
                by: Vec::new(),
                more: 0,
            });
            match &who {
                Some(who) if extension.by.len() < NAMED => extension.by.push(who.clone()),
                _ => extension.more += 1,
            }
        }
    }
    needed.into_values().take(MOST).collect()
}

/// Those that a site does not have by itself, first the ones that a person can add.
fn missing(extensions: &[NeededExtension]) -> (Vec<String>, Vec<String>) {
    let missing = extensions.iter().filter(|extension| {
        !BUILT_IN.contains(&extension.name.as_str())
            && Extension::of_composer(&extension.name).is_none_or(|known| known.kind != ExtensionKind::Needed)
    });
    let (add, not): (Vec<_>, Vec<_>) =
        missing.partition(|extension| Extension::of_composer(&extension.name).is_some_and(Extension::offered));
    let names = |list: Vec<&NeededExtension>| list.into_iter().take(8).map(|one| one.name.clone()).collect();
    (names(add), names(not))
}
