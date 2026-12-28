//! The installed packages of the last good build of each site, so that the next one unpacks them in a second.
//!
//! `installed/<site>` has one packed file for PHP and one for the frontend. Beside each stands `<part>.json`,
//! which comes last and names the file by its sum. So a cut at any moment leaves the old one or the new one.
//! The file is root's, and a build only ever reads it. Each was packed before any code of the app or of a
//! package ran, see [`super::packages`] and `frontend/clean.rs`, in a step that does nothing else.

use std::fs::{self, File, Permissions};
use std::io::{self, BufReader, Read};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::build::Packages;
use sokmo_engine::build::packages::KEPT_INSTALLED;
use sokmo_engine::job::JobProblem;

use super::super::now;
use super::archive::{self, Limits, Unpacked, link_stays};
use super::{MIB, give, kept, list, plain_file, remove_folder, sha256, there};
use crate::host::{self, Host, Room};
use files::Wanted;

pub(super) mod files;
pub(super) mod steps;

/// All sites of a server together: a twentieth of its disk, and within these.
const LIMIT: (u64, u64) = (1024 * MIB, 5 * 1024 * MIB);

/// Where a step finds the packed packages, and where it writes new ones.
pub const PACKED: &str = "/var/build/installed";
pub const NEW: &str = "/var/build/keep";
const FILE: &str = "packages.tar.zst";

/// How a script says that it could not unpack them.
pub const NOT_UNPACKED: i32 = 91;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Php,
    Frontend,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Self::Php => "php",
            Self::Frontend => "frontend",
        }
    }

    /// The folder of the app with the packages.
    pub fn folder(self) -> &'static str {
        match self {
            Self::Php => "vendor",
            Self::Frontend => "node_modules",
        }
    }

    /// Unpacks what is kept in the place of what is there, and says it.
    pub fn unpack(self) -> String {
        let folder = self.folder();
        format!(
            "(set -o pipefail; rm -rf {folder} && mkdir {folder} && cd {folder} && \
             zstd -dcq {PACKED} | /usr/sbin/sokmo-agent build unpack) || exit {NOT_UNPACKED}\necho '{}'",
            Packages::Kept.message()
        )
    }

    /// Packs them. When that does not work, the build goes on without.
    pub fn pack(self) -> String {
        format!(
            "(set -o pipefail; ulimit -f {}; tar --format=pax -cf - {} | zstd -q -1 -T0 -o {NEW}/{FILE}) || {{
    rm -f {NEW}/{FILE}
    echo 'These packages are not kept for the next build: they are too large, or could not be packed.'
}}",
            KEPT_INSTALLED * 1024,
            self.folder(),
        )
    }
}

/// `<part>.json`.
#[derive(Serialize, Deserialize)]
struct Whole {
    files: String,
    tools: String,
    /// The sum of the packed file, which is also in its name.
    sha256: String,
    /// The last build with it, in seconds since 1970.
    used: u64,
}

/// What one site has.
pub struct Installed {
    folder: PathBuf,
}

impl Installed {
    pub fn new(root: &Path, site: u64) -> Self {
        Self {
            folder: folder(root, site),
        }
    }

    fn about(&self, part: Part) -> PathBuf {
        self.folder.join(format!("{}.json", part.name()))
    }

    /// The packed file for exactly these packages, or why there is none.
    pub fn find(&self, part: Part, wanted: &Wanted) -> Result<PathBuf, Packages> {
        let about = self.about(part);
        let whole = read(&about).ok_or(Packages::NothingKept)?;
        if whole.files != wanted.files {
            return Err(Packages::Changed);
        }
        if whole.tools != wanted.tools {
            return Err(Packages::Versions);
        }
        let packed = packed(&about, &whole);
        if !sha256(&packed).is_ok_and(|sum| sum == whole.sha256) {
            return Err(Packages::Unusable);
        }
        // Without it, they go a little too early.
        let _ = write(
            &about,
            &Whole {
                used: now().as_secs(),
                ..whole
            },
        );
        Ok(packed)
    }

    /// They did not work, so no later build tries them again. [`tidy`] removes the packed file.
    pub fn forget(&self, part: Part) -> Result<()> {
        there(fs::remove_file(self.about(part)))?;
        Ok(())
    }

    /// Takes the packed file from `made`, a folder of [`NEW`]. The one from before goes in [`tidy`], when the build
    /// ends. The folder of the site is there as long as the site is.
    pub fn keep(&self, host: &impl Host, part: Part, wanted: Wanted, made: &Path) -> Result<()> {
        let made = made.join(FILE);
        let file = plain_file(&made)?;
        ensure!(
            file.metadata()?.len() <= u64::from(KEPT_INSTALLED) * MIB,
            "They are too large"
        );
        give(host, &made, "root")?;
        // A step reads it as the user of builds. Nobody else gets into the folders above.
        file.set_permissions(Permissions::from_mode(0o644))?;
        file.sync_all()?;
        let whole = Whole {
            files: wanted.files,
            tools: wanted.tools,
            sha256: sha256(&made)?,
            used: now().as_secs(),
        };
        let about = self.about(part);
        fs::rename(&made, packed(&about, &whole))?;
        File::open(&self.folder)?.sync_all()?;
        write(&about, &whole)
    }
}

pub fn folder(root: &Path, site: u64) -> PathBuf {
    root.join("installed").join(site.to_string())
}

fn read(about: &Path) -> Option<Whole> {
    let whole: Whole = serde_json::from_slice(&fs::read(about).ok()?).ok()?;
    // It becomes a part of a path.
    whole.sha256.bytes().all(|b| b.is_ascii_hexdigit()).then_some(whole)
}

fn write(about: &Path, whole: &Whole) -> Result<()> {
    host::replace(about, &serde_json::to_vec(whole)?, 0o600)
}

/// `php.json` has `php-<sum>.tar.zst` beside it.
fn packed(about: &Path, whole: &Whole) -> PathBuf {
    let part = about.file_stem().and_then(|name| name.to_str()).unwrap_or_default();
    about.with_file_name(format!("{part}-{}.tar.zst", whole.sha256))
}

/// Removes what a cut left, then the packages that were not used for the longest time: until all of them are
/// within their limit, and `needed` bytes are free. No build runs meanwhile.
pub fn tidy(root: &Path, room: &Room, needed: u64, gone: &dyn Fn(&Path) -> bool) -> Result<()> {
    let mut all = Vec::new();
    for site in list(&root.join("installed"))? {
        if gone(&site) || kept::is_old(&site) {
            kept::discard(&site)?;
            continue;
        }
        let entries = list(&site)?;
        let mut stays = Vec::new();
        for about in entries
            .iter()
            .filter(|path| path.extension().is_some_and(|end| end == "json"))
        {
            let Some(whole) = read(about) else { continue };
            let packed = packed(about, &whole);
            if let Some(size) = there(fs::symlink_metadata(&packed))? {
                stays.extend([about.clone(), packed.clone()]);
                all.push((whole.used, size.len(), about.clone(), packed));
            }
        }
        for path in entries.iter().filter(|path| !stays.contains(path)) {
            remove(path)?;
        }
    }
    all.sort_by_key(|(used, ..)| std::cmp::Reverse(*used));
    let limit = (room.size / 20).clamp(LIMIT.0, LIMIT.1);
    let (mut total, mut free) = (all.iter().map(|(_, size, ..)| size).sum::<u64>(), room.free);
    while total > limit || free < needed {
        let Some((_, size, about, packed)) = all.pop() else {
            break;
        };
        there(fs::remove_file(about))?;
        there(fs::remove_file(packed))?;
        total -= size;
        free += size;
    }
    Ok(())
}

fn remove(path: &Path) -> Result<()> {
    if fs::symlink_metadata(path).is_ok_and(|about| about.is_dir()) {
        remove_folder(path)
    } else {
        there(fs::remove_file(path))?;
        Ok(())
    }
}

/// Whether this folder has only what [`unpack`] takes: files with one name, folders, and links that stay in it.
pub fn stays_inside(folder: &Path) -> io::Result<bool> {
    // How many folders are between a link and the top.
    let mut open = vec![(folder.to_owned(), 0)];
    while let Some((path, depth)) = open.pop() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                open.push((entry.path(), depth + 1));
            } else if kind.is_symlink() {
                if !link_stays(&fs::read_link(entry.path())?, depth) {
                    return Ok(false);
                }
            } else if !kind.is_file() || entry.metadata()?.nlink() > 1 {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// `sokmo-agent build unpack`: unpacks what [`Part::pack`] made from standard input into the folder it runs in.
pub fn unpack() -> i32 {
    match unpack_into(BufReader::new(io::stdin().lock()), Path::new(".")) {
        Ok(_) => 0,
        Err(_) => 1,
    }
}

pub(super) fn unpack_into(packed: impl Read, folder: &Path) -> Result<Unpacked, JobProblem> {
    let limits = Limits {
        bytes: 4096 * MIB,
        files: 1_000_000,
        repository: false,
    };
    archive::unpack(packed, folder, limits)
}

/// Puts the folder that npm made into the app, in the place of one that is there. Nothing of the build runs.
pub fn move_into(app: &Path, made: &Path) -> Result<()> {
    let name = made.file_name().context("Bad path")?;
    let place = app.join(name);
    remove(&place)?;
    there(fs::rename(made, place))?;
    Ok(())
}
