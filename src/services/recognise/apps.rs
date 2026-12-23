//! Apps in the folders of a repository, for one without a Laravel app at its top.

use std::time::Duration;

use serde::Serialize;
use sokmo_engine::php::Day;
use tokio::time::timeout;

use super::{CARGO, COMPOSER, Entry, Files, Found, GO, Kind, PACKAGE, Repository, recognise};

/// For both requests together.
pub const TIME: Duration = Duration::from_secs(6);
/// Folders at the top that are looked into.
const FOLDERS: usize = 20;
/// Apps that are read.
const APPS: usize = 12;

/// Where the apps of a repository usually stand.
const USUAL: [&str; 10] = [
    "apps", "services", "packages", "projects", "sites", "backend", "api", "server", "web", "app",
];

/// Folders that belong to one app, or hold no app to deploy.
const SKIPPED: [&str; 22] = [
    "assets",
    "bin",
    "bootstrap",
    "build",
    "config",
    "database",
    "dist",
    "docs",
    "example",
    "examples",
    "fixtures",
    "lang",
    "node_modules",
    "public",
    "resources",
    "routes",
    "scripts",
    "storage",
    "target",
    "test",
    "tests",
    "vendor",
];

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct App {
    /// From the top of the repository, such as `apps/shop`.
    pub folder: String,
    /// `None` for an app that Sokmo cannot run.
    pub kind: Option<Kind>,
    /// What it is then, such as `nextjs`.
    pub other: Option<&'static str>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Apps {
    /// The ones Sokmo can run first.
    pub list: Vec<App>,
    /// Folders that were left out, because a repository can have very many.
    pub more: usize,
    /// The provider did not answer, or not in time.
    pub unread: bool,
}

struct Candidate {
    folder: String,
    manifest: &'static str,
    rank: u8,
}

/// Looks two folders deep with two requests, whatever the size of the repository. `files` are the
/// ones [`super::read`] got from its top.
pub async fn search(repository: &impl Repository, files: &Files, today: Day) -> Apps {
    let mut folders: Vec<&str> = files
        .names
        .iter()
        .filter_map(|name| name.strip_suffix('/'))
        .filter(|name| !name.starts_with('.') && !SKIPPED.contains(name))
        .collect();
    folders.sort_by_key(|name| USUAL.iter().position(|usual| usual == name).unwrap_or(USUAL.len()));
    let more = folders.len().saturating_sub(FOLDERS);
    folders.truncate(FOLDERS);
    if folders.is_empty() {
        return Apps::default();
    }
    let folders: Vec<String> = folders.into_iter().map(str::to_owned).collect();

    match timeout(TIME, look(repository, &folders, today)).await {
        Ok(Ok(mut apps)) => {
            apps.more += more;
            apps
        }
        _ => Apps {
            unread: true,
            ..Apps::default()
        },
    }
}

async fn look(repository: &impl Repository, folders: &[String], today: Day) -> laravel::Result<Apps> {
    let opened = repository.look(folders).await?;
    let mut candidates = Vec::new();
    for (folder, found) in folders.iter().zip(&opened) {
        let Some(Found::Folder(entries)) = found else { continue };
        let own = candidate(folder.clone(), entries);
        // An app has folders of its own, and those are not more apps.
        let deeper = own.as_ref().is_none_or(|own| own.manifest == PACKAGE);
        candidates.extend(own);
        if deeper {
            let inside = entries
                .iter()
                .filter(|entry| entry.folder && !entry.name.starts_with('.'));
            candidates.extend(
                inside
                    .filter(|entry| !SKIPPED.contains(&entry.name.as_str()))
                    .filter_map(|entry| candidate(format!("{folder}/{}", entry.name), &entry.inside)),
            );
        }
    }
    candidates.sort_by_key(|candidate| candidate.rank);
    let more = candidates.len().saturating_sub(APPS);
    candidates.truncate(APPS);
    if candidates.is_empty() {
        return Ok(Apps::default());
    }

    let paths: Vec<String> = candidates
        .iter()
        .map(|candidate| format!("{}/{}", candidate.folder, candidate.manifest))
        .collect();
    let texts = repository.look(&paths).await?;
    let mut list: Vec<App> = candidates
        .into_iter()
        .zip(texts)
        .filter_map(|(candidate, found)| {
            let Some(Found::File(Some(text))) = found else {
                return None;
            };
            let mut files = Files::default();
            files.names.insert(candidate.manifest.to_owned());
            files.texts.insert(candidate.manifest.to_owned(), text);
            let project = recognise(&files, today);
            let app = App {
                folder: candidate.folder,
                kind: project.kind.value,
                other: project.other.filter(|other| *other != "php_package"),
            };
            // A package or a tool of the repository is not an app.
            (app.kind.is_some() || app.other.is_some()).then_some(app)
        })
        .collect();
    list.sort_by(|a, b| (a.kind.is_none(), &a.folder).cmp(&(b.kind.is_none(), &b.folder)));
    Ok(Apps {
        list,
        more,
        unread: false,
    })
}

fn candidate(folder: String, entries: &[Entry]) -> Option<Candidate> {
    let has = |name: &str, folder: bool| entries.iter().any(|entry| entry.name == name && entry.folder == folder);
    let manifest = [COMPOSER, CARGO, GO, PACKAGE]
        .into_iter()
        .find(|name| has(name, false))?;
    let laravel = has("artisan", false) || has("resources", true);
    Some(Candidate {
        folder,
        manifest,
        rank: match manifest {
            PACKAGE => 2,
            _ if laravel => 0,
            _ => 1,
        },
    })
}
