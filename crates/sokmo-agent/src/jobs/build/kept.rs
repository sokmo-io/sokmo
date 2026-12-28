//! What a site keeps from one build to the next, so that packages are downloaded once: those of Composer in
//! `packages/<site>`, and those of the frontend in `frontend/<site>/<package manager>`. What was made of them is
//! in [`installed`].

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use sokmo_engine::build::frontend::KEPT_FRONTEND;
use sokmo_engine::build::{BuildWork, KEPT_PACKAGES, PackageManager};

use super::{
    DISK_NEEDED, FRONTEND_DISK, MIB, installed, known, list, make_for_builds, node, remove_folder, reserve, there,
};
use crate::host::{self, Host};

/// At the front of the name of a folder that is being removed.
const OLD: &str = "old-";

/// Keeps the packages of each site within their limit, and removes those of a site that is gone.
pub fn tidy(host: &impl Host, root: &Path) -> Result<()> {
    let packages = list(&root.join("packages"))?;
    let frontends = list(&root.join("frontend"))?;
    // After the list: a folder comes only while its site is registered.
    let sites = host.records().ok().map(|records| {
        let sites = records.iter().map(|record| record.site.id.to_string());
        sites.collect::<BTreeSet<_>>()
    });
    let gone = |kept: &Path| {
        let site = kept.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        sites.as_ref().is_some_and(|sites| !sites.contains(site))
    };
    for kept in packages {
        if gone(&kept) {
            remove_folder(&kept)?;
        } else {
            keep_newest(&kept, u64::from(KEPT_PACKAGES) * MIB)?;
        }
    }
    for kept in frontends {
        if gone(&kept) {
            discard(&kept)?;
            continue;
        }
        for manager in list(&kept)? {
            if is_old(&manager) {
                discard(&manager)?;
            } else {
                keep_whole(&manager, u64::from(KEPT_FRONTEND) * MIB)?;
            }
        }
    }
    let room = host.room(&root.to_string_lossy())?;
    // The largest build finds its room, so what is kept is never the reason that one does not begin.
    let needed = reserve(&room) + DISK_NEEDED + FRONTEND_DISK;
    installed::tidy(root, &room, needed, &gone)?;
    node::tidy(&root.join("node"))
}

/// Makes the folder for the packages of a site. Its removal takes the same lock, so none comes back after it.
pub fn keep(host: &impl Host, root: &Path, work: &BuildWork) -> Result<()> {
    let _lock = host::configure_lock(host)?;
    known(host, work)?;
    if work.fresh {
        forget(root, work.site)?;
    }
    let installed = installed::folder(root, work.site);
    if !installed.is_dir() {
        fs::create_dir(installed)?;
    }
    let kept = root.join("packages").join(work.site.to_string());
    make_for_builds(host, &kept)?;
    let Some(wanted) = &work.frontend else {
        return Ok(());
    };
    let kept = frontend(root, work.site, wanted.manager);
    let site = kept.parent().context("Bad path")?;
    // The app changed its package manager, so nobody needs the packages of the other one.
    for other in list(site)?.iter().filter(|other| **other != kept) {
        discard(other)?;
    }
    if !site.is_dir() {
        fs::create_dir(site)?;
    }
    make_for_builds(host, &kept)
}

/// Where a site keeps the packages of this manager.
pub fn frontend(root: &Path, site: u64, manager: PackageManager) -> PathBuf {
    root.join("frontend").join(site.to_string()).join(manager.name())
}

/// With the site goes what it kept.
pub fn forget(root: &Path, site: u64) -> Result<()> {
    remove_folder(&root.join("packages").join(site.to_string()))?;
    discard(&root.join("frontend").join(site.to_string()))?;
    discard(&installed::folder(root, site))
}

pub(super) fn is_old(folder: &Path) -> bool {
    folder
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(OLD))
}

/// Removes a folder that is broken as soon as a part of it is missing. It gets another name first, so a cut in
/// the middle leaves nothing that looks like a smaller one. The next build removes the rest.
pub(super) fn discard(folder: &Path) -> Result<()> {
    if is_old(folder) {
        return remove_folder(folder);
    }
    let name = folder.file_name().and_then(|name| name.to_str()).context("Bad path")?;
    let old = folder.with_file_name(format!("{OLD}{name}"));
    remove_folder(&old)?;
    there(fs::rename(folder, &old))?;
    remove_folder(&old)
}

/// npm gets one file again that is missing. The others count on what they unpacked once, so with them it is
/// all or nothing. The folder itself comes again with the next build.
fn keep_whole(folder: &Path, most: u64) -> Result<()> {
    if folder
        .file_name()
        .is_some_and(|name| name == PackageManager::Npm.name())
    {
        keep_newest(folder, most)
    } else if size_and_use(folder)?.0 > most {
        discard(folder)
    } else {
        Ok(())
    }
}

/// Composer looks at a file it uses, so the oldest look is the least needed. A copy of a repository is one
/// thing: without a part of it, it is broken.
pub(super) fn keep_newest(folder: &Path, most: u64) -> Result<()> {
    let mut kept = Vec::new();
    let mut open = vec![folder.to_owned()];
    while let Some(folder) = open.pop() {
        let whole = folder.file_name().is_some_and(|name| name == "vcs");
        for entry in there(fs::read_dir(&folder))?.into_iter().flatten() {
            let entry = entry?;
            let Some(about) = there(entry.metadata())? else {
                continue;
            };
            if about.is_dir() && !whole {
                open.push(entry.path());
                continue;
            }
            let (size, used) = if about.is_dir() {
                size_and_use(&entry.path())?
            } else {
                (about.len(), last_use(&about)?)
            };
            kept.push((used, size, entry.path(), about.is_dir()));
        }
    }
    kept.sort_by_key(|(used, ..)| std::cmp::Reverse::<SystemTime>(*used));
    let mut total = 0;
    for (_, size, path, is_folder) in kept {
        total += size;
        if total > most {
            if is_folder {
                remove_folder(&path)?;
            } else {
                there(fs::remove_file(path))?;
            }
        }
    }
    Ok(())
}

fn last_use(about: &fs::Metadata) -> Result<SystemTime> {
    Ok(about.accessed()?.max(about.modified()?))
}

/// Only its files say when a folder was used: to list it, as this does, counts as a look at the folder itself.
fn size_and_use(folder: &Path) -> Result<(u64, SystemTime)> {
    let (mut size, mut used) = (0, SystemTime::UNIX_EPOCH);
    for entry in there(fs::read_dir(folder))?.into_iter().flatten() {
        let entry = entry?;
        // The entry itself, not what a link leads to.
        let Some(about) = there(entry.metadata())? else {
            continue;
        };
        let (more, when) = if about.is_dir() {
            size_and_use(&entry.path())?
        } else {
            (about.len(), last_use(&about)?)
        };
        size += more;
        used = used.max(when);
    }
    Ok((size, used))
}
