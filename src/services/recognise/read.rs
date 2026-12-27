use std::time::Duration;

use tokio::time::{Instant, timeout_at};

use super::{COMPOSE, Files};

/// One name in a folder of a repository.
pub struct Entry {
    pub name: String,
    /// A folder, and not a file. A link is neither, and is left out.
    pub folder: bool,
    /// In bytes, when the provider says it.
    pub size: Option<u64>,
    /// What is in a folder, when [`Repository::look`] found it.
    pub inside: Vec<Entry>,
}

/// What stands at a path.
pub enum Found {
    /// `None` when it is not text, or too long.
    File(Option<String>),
    /// The names in it, with one level below them.
    Folder(Vec<Entry>),
}

/// One commit or branch of a repository, at any Git provider.
pub trait Repository: Sync {
    /// The names in a folder; the top is an empty path. A folder that is not there has none.
    fn list(&self, folder: &[&str]) -> impl Future<Output = laravel::Result<Vec<Entry>>> + Send;

    /// A small text file. `None` when it is not there, is too large or is not text.
    fn text(&self, path: &[&str]) -> impl Future<Output = laravel::Result<Option<String>>> + Send;

    /// Several files and folders in one request, in the order of `paths`.
    fn look(&self, paths: &[String]) -> impl Future<Output = laravel::Result<Vec<Option<Found>>>> + Send;
}

/// For all requests together, so a slow provider does not hold up the page.
pub const TIME: Duration = Duration::from_secs(8);
const FILE_SIZE: u64 = 1_048_576;
/// Requests at the same time.
const LANES: usize = 4;

/// Read when they are at the top.
const TOP: [&str; 15] = [
    "composer.json",
    "composer.lock",
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "rust-toolchain",
    "go.mod",
    "package.json",
    ".nvmrc",
    ".node-version",
    ".env.example",
    COMPOSE[0],
    COMPOSE[1],
    COMPOSE[2],
    COMPOSE[3],
];

/// Read in an app of that language: the file at the top, and what to open below its folders.
const BELOW: [(&str, &[&str], &[&str]); 3] = [
    (
        "composer.json",
        &["routes/console.php", "bootstrap/app.php", "app/Console/Kernel.php"],
        &["app/Jobs"],
    ),
    ("Cargo.toml", &["src/console/mod.rs"], &["src/jobs"]),
    ("go.mod", &["commands/schedule.go"], &["cmd", "jobs"]),
];

/// Read at the top when none of the files above names a language that Sokmo runs.
const OTHER: [&str; 4] = ["requirements.txt", "pyproject.toml", "Gemfile", "mix.exs"];

enum Wanted {
    File(&'static str),
    Folder(&'static str),
}

/// Reads what [`super::recognise`] needs: the names at the top, at most 12 files there and 4 files
/// and folders below for each language, in a limited time. An app in another language has none of
/// those, and at most 4 files of its own. Fails only when the top cannot be read.
pub async fn read(repository: &impl Repository) -> laravel::Result<Files> {
    let until = Instant::now() + TIME;
    let slow = |_| laravel::Error::msg("The repository took too long to answer.");
    let top = timeout_at(until, repository.list(&[])).await.map_err(slow)??;

    let mut files = Files::default();
    for entry in &top {
        let end = if entry.folder { "/" } else { "" };
        files.names.insert(format!("{}{end}", entry.name));
    }
    let mut wanted = Vec::new();
    let known = BELOW.iter().any(|(manifest, ..)| files.has(manifest));
    let other = OTHER.into_iter().filter(|_| !known);
    for name in TOP.into_iter().chain(other) {
        match top.iter().find(|entry| entry.name == name && !entry.folder) {
            Some(entry) if entry.size.is_some_and(|size| size > FILE_SIZE) => files.unread.push(name.to_owned()),
            Some(_) => wanted.push(Wanted::File(name)),
            None => {}
        }
    }
    let inside = |path: &str| {
        let folder = path.split('/').next().unwrap_or_default();
        files.names.contains(&format!("{folder}/"))
    };
    for (manifest, below, folders) in BELOW {
        if files.has(manifest) {
            wanted.extend(below.iter().filter(|path| inside(path)).map(|path| Wanted::File(path)));
            wanted.extend(
                folders
                    .iter()
                    .filter(|path| inside(path))
                    .map(|path| Wanted::Folder(path)),
            );
        }
    }

    let lane = |first: usize| {
        let wanted = &wanted;
        async move {
            let mut part = Files::default();
            for next in wanted.iter().skip(first).step_by(LANES) {
                part.take(repository, next, until).await;
            }
            part
        }
    };
    let (a, b, c, d) = tokio::join!(lane(0), lane(1), lane(2), lane(3));
    for part in [a, b, c, d] {
        files.texts.extend(part.texts);
        files.folders.extend(part.folders);
        files.unread.extend(part.unread);
    }
    files.unread.sort_unstable();
    Ok(files)
}

/// The same app at a later commit, with one request: only what says which PHP it asks for, whether it has
/// jobs, and which pages it has.
pub async fn read_again(repository: &impl Repository) -> laravel::Result<Files> {
    let paths = [
        "composer.json",
        "composer.lock",
        "app/Jobs",
        "Cargo.toml",
        "src/jobs",
        "go.mod",
        "jobs",
        "public",
        "routes/web.php",
        "routes/auth.php",
        "src/routes/web.rs",
        "routes/web.go",
    ]
    .map(str::to_owned);
    let slow = |_| laravel::Error::msg("The repository took too long to answer.");
    let found = timeout_at(Instant::now() + TIME, repository.look(&paths))
        .await
        .map_err(slow)??;
    let mut files = Files::default();
    for (path, found) in paths.into_iter().zip(found) {
        match found {
            Some(Found::File(Some(text))) => {
                files.names.insert(path.clone());
                files.texts.insert(path, text);
            }
            Some(Found::File(None)) => files.unread.push(path),
            Some(Found::Folder(entries)) => {
                files.folders.insert(path, names(entries));
            }
            None => {}
        }
    }
    Ok(files)
}

/// A folder ends with `/`.
pub(super) fn names(entries: Vec<Entry>) -> Vec<String> {
    let names = entries.into_iter().map(|entry| {
        let end = if entry.folder { "/" } else { "" };
        entry.name + end
    });
    names.collect()
}

impl Files {
    async fn take(&mut self, repository: &impl Repository, next: &Wanted, until: Instant) {
        match *next {
            Wanted::File(name) => {
                let path: Vec<&str> = name.split('/').collect();
                match timeout_at(until, repository.text(&path)).await {
                    Ok(Ok(Some(text))) => {
                        self.texts.insert(name.to_owned(), text);
                    }
                    // Only the names at the top are known to be there.
                    Ok(Ok(None)) if path.len() > 1 => {}
                    _ => self.unread.push(name.to_owned()),
                }
            }
            Wanted::Folder(name) => {
                let path: Vec<&str> = name.split('/').collect();
                match timeout_at(until, repository.list(&path)).await {
                    Ok(Ok(entries)) => {
                        self.folders.insert(name.to_owned(), names(entries));
                    }
                    _ => self.unread.push(name.to_owned()),
                }
            }
        }
    }
}
