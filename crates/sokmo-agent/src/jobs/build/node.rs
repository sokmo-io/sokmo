//! The Node.js that builds. It is in the agent's own folder, so one that the owner installed stays as it is.
//!
//! `node/<version>` holds one version, and `node/<version>.json` says that it is whole and when a build used
//! it last. A folder without that file is the rest of something that was cut off.

use std::fmt;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Error, Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::build::frontend::is_node_version;
use sokmo_engine::job::JobProblem;

use super::super::now;
use super::source::{Look, Patience, looks, request};
use super::{MIB, Watch, list, remove_folder, sha256, there};
use crate::host::{self, Host};

const SOURCE: &str = "https://nodejs.org/dist";
/// The packed program has 25 to 60 MB.
const LARGEST: &str = "150000000";
/// The list of one version has about 4 KB.
const LONGEST_TEXT: u64 = 1024 * 1024;
/// What one more version takes while it is unpacked: about 60 MB packed and 200 MB unpacked.
const ROOM: u64 = 300 * MIB;
/// No build used a version for this long, so it goes.
const UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const XZ: &str = "/usr/bin/xz";

/// Nothing can go on without this Node.js.
const NEEDED: Patience = Patience {
    tries: "3",
    text: "90",
    program: "240",
};

/// The build has another one to go on with.
const EXTRA: Patience = Patience {
    tries: "0",
    text: "5",
    program: "60",
};

/// Why there is no Node.js, in the chain of an error. Any other reason is about nodejs.org.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reason {
    NoSuchVersion,
    NotSaved,
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoSuchVersion => "nodejs.org has no such version of Node.js",
            Self::NotSaved => "Could not save Node.js",
        })
    }
}

pub fn problem(error: &Error) -> JobProblem {
    match error.downcast_ref() {
        Some(Reason::NoSuchVersion) => JobProblem::NodeVersion,
        Some(Reason::NotSaved) => JobProblem::NodeNotSaved,
        None => JobProblem::NodeSource,
    }
}

/// For the log of a build, instead of the whole command. What curl itself said is in the journal.
fn no_answer(_: Error) -> Error {
    Error::msg("nodejs.org gave no answer that can be used")
}

/// Beside the folder of a version, once all of it is on the disk.
#[derive(Serialize, Deserialize)]
struct Whole {
    /// The SHA-256 of `bin/node`, by far its largest file.
    program: String,
    /// The SHA-256 of what `bin/npm` leads to. Each package manager comes through it.
    npm: String,
    /// The last build with it, in seconds since 1970.
    used: u64,
}

/// One file of nodejs.org.
struct Published {
    version: String,
    file: String,
    sha256: String,
}

pub struct Node<'a, H> {
    pub host: &'a H,
    pub folder: PathBuf,
    pub watch: &'a Watch<'a, H>,
}

impl<H: Host> Node<'_, H> {
    pub fn program(&self, version: &str) -> PathBuf {
        self.folder.join(version)
    }

    fn about(&self, version: &str) -> PathBuf {
        self.folder.join(format!("{version}.json"))
    }

    fn whole(&self, version: &str) -> Option<Whole> {
        serde_json::from_slice(&fs::read(self.about(version)).ok()?).ok()
    }

    /// Whether this version is here and still as it came.
    fn good(&self, version: &str) -> bool {
        is_node_version(version)
            && self
                .whole(version)
                .is_some_and(|whole| sums(&self.program(version)).is_ok_and(|sums| sums == (whole.program, whole.npm)))
    }

    /// The newest good version here of this major version.
    fn here(&self, major: &str) -> Option<String> {
        let mut versions: Vec<_> = list(&self.folder)
            .ok()?
            .iter()
            .filter_map(|path| Some(path.file_name()?.to_str()?.to_owned()))
            .filter(|version| is_node_version(version) && major_of(version) == major)
            .collect();
        versions.sort_by_key(|version| std::cmp::Reverse(numbers(version)));
        versions.into_iter().find(|version| self.good(version))
    }

    /// The version that builds: exactly `wanted`, or the newest of the major version `wanted`, which is `least` or
    /// newer. `say` writes in the log.
    pub fn ready(&self, wanted: &str, least: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<String> {
        let version = if is_node_version(wanted) {
            if !self.good(wanted) {
                self.needed(wanted, None, say)?;
            }
            wanted.to_owned()
        } else {
            self.newest(wanted, least, say)?
        };
        // Without it, the version goes a little too early and comes again.
        let _ = self.used(&version);
        Ok(version)
    }

    /// Gets a version that the build cannot do without.
    fn needed(&self, wanted: &str, least: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<String> {
        let new = self.published(wanted, &NEEDED)?;
        ensure!(reaches(&new.version, least), Reason::NoSuchVersion);
        // The build then ends with the reason that the disk gives.
        ensure!(!self.watch.is_short(ROOM)?, Reason::NotSaved);
        self.get(&new, &NEEDED, say)?;
        Ok(new.version)
    }

    fn newest(&self, major: &str, least: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<String> {
        // One that is too old for this app is not used, also when nodejs.org is silent.
        let Some(old) = self.here(major).filter(|old| reaches(old, least)) else {
            let version = self.needed(major, least, say)?;
            let _ = self.looked(major, true);
            return Ok(version);
        };
        let last = fs::read(self.last_look(major)).ok();
        let last: Option<Look> = last.and_then(|last| serde_json::from_slice(&last).ok());
        if !looks(last, now().as_secs(), false, false) {
            return Ok(old);
        }
        Ok(self.newer(major, &old, say).unwrap_or_else(|error| {
            say(&format!(
                "Could not look for a newer Node.js: {error:#}. This build uses {old}."
            ));
            old
        }))
    }

    /// Looks for a newer one. Never gives an older one: a version can be taken back.
    fn newer(&self, major: &str, old: &str, say: &mut dyn FnMut(&str)) -> Result<String> {
        // Before it begins: a look that is cut off did not work either.
        self.looked(major, false)?;
        let new = self.published(major, &EXTRA)?;
        let newer = numbers(&new.version) > numbers(old);
        if newer {
            // An update that can wait does not take the room that the build needs, and is no reason to end it.
            ensure!(self.watch.lacks(ROOM)?.is_none(), "the disk has too little room for it");
            self.get(&new, &EXTRA, say)?;
            say(&format!(
                "Node.js was brought up to date, from {old} to {}.",
                new.version
            ));
        }
        let _ = self.looked(major, true);
        Ok(if newer { new.version } else { old.to_owned() })
    }

    fn last_look(&self, major: &str) -> PathBuf {
        self.folder.join(format!("look-{major}.json"))
    }

    fn looked(&self, major: &str, worked: bool) -> Result<()> {
        let look = Look {
            at: now().as_secs(),
            worked,
        };
        host::replace(self.last_look(major), &serde_json::to_vec(&look)?, 0o600).context(Reason::NotSaved)
    }

    fn used(&self, version: &str) -> Result<()> {
        let whole = Whole {
            used: now().as_secs(),
            ..self.whole(version).context("It is gone")?
        };
        host::replace(self.about(version), &serde_json::to_vec(&whole)?, 0o600)
    }

    /// The file of an exact version, or of the newest one of a major version.
    fn published(&self, wanted: &str, patience: &Patience) -> Result<Published> {
        let exact = is_node_version(wanted);
        let folder = if exact {
            format!("v{wanted}")
        } else {
            format!("latest-v{wanted}.x")
        };
        let address = format!("{SOURCE}/{folder}/SHASUMS256.txt");
        // Without `--fail`, the number of the answer tells a version that does not exist from a server that is
        // silent.
        let request = request(patience, patience.text);
        let request = request.into_iter().filter(|arg| *arg != "--fail");
        let args: Vec<_> = request
            .chain(["--write-out", "\n%{http_code}", address.as_str()])
            .collect();
        let answer = self
            .host
            .short("/usr/bin/curl", &args, LONGEST_TEXT)
            .map_err(no_answer)?;
        let (sums, code) = answer.trim_end().rsplit_once('\n').unwrap_or(("", &answer));
        if code == "404" {
            return Err(Error::msg(Reason::NoSuchVersion));
        }
        ensure!(code == "200", "nodejs.org answered with {code:.3}");
        let packed = if self.host.exists(XZ)? { "tar.xz" } else { "tar.gz" };
        let end = format!("-linux-{}.{packed}", processor()?);
        let found = sums.lines().find_map(|line| {
            let (sha256, file) = line.split_once("  ")?;
            let version = file.strip_prefix("node-v")?.strip_suffix(&end)?;
            Some(Published {
                version: version.to_owned(),
                file: file.to_owned(),
                sha256: sha256.to_ascii_lowercase(),
            })
        });
        let found = found.context("nodejs.org has no Node.js for this processor in this version")?;
        let fits = |version: &str| {
            is_node_version(version)
                && if exact {
                    version == wanted
                } else {
                    major_of(version) == wanted
                }
        };
        ensure!(fits(&found.version), "nodejs.org named another version of Node.js");
        ensure!(
            found.sha256.len() == 64 && found.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "No SHA-256 for Node.js"
        );
        Ok(found)
    }

    fn get(&self, new: &Published, patience: &Patience, say: &mut dyn FnMut(&str)) -> Result<()> {
        say(&format!("Getting Node.js {}", new.version));
        let packed = self.folder.join("new.tar");
        let folder = self.folder.join("new");
        let got = self
            .download(new, patience, &packed)
            .and_then(|()| self.keep(new, &packed, &folder).context(Reason::NotSaved));
        let _ = fs::remove_file(&packed);
        let _ = remove_folder(&folder);
        got
    }

    fn download(&self, new: &Published, patience: &Patience, to: &Path) -> Result<()> {
        let path = to.to_str().context("Bad path")?;
        // 23: curl could not write the file.
        let write = [
            "--output",
            path,
            "--max-filesize",
            LARGEST,
            "--write-out",
            "%{exitcode}",
        ];
        let address = format!("{SOURCE}/v{}/{}", new.version, new.file);
        let args = [&request(patience, patience.program)[..], &write, &[&address]].concat();
        let ended = self.host.run("/usr/bin/curl", &args, &[], &[0, 23]);
        if ended.map_err(no_answer)? == "23" {
            return Err(Error::msg(Reason::NotSaved));
        }
        ensure!(
            sha256(to).context(Reason::NotSaved)? == new.sha256,
            "Node.js is not the published file"
        );
        Ok(())
    }

    /// All of it is on the disk before a file says so: a power cut must not leave a half version that counts.
    fn keep(&self, new: &Published, packed: &Path, folder: &Path) -> Result<()> {
        remove_folder(folder)?;
        fs::create_dir(folder)?;
        let text = folder.to_str().context("Bad path")?;
        let inside = new.file.split(".tar.").next().unwrap_or_default();
        // A third of it is for programs in C and for people. Its name at the front keeps a folder of npm with
        // the same end.
        let without = ["include", "share"].map(|part| format!("--exclude={inside}/{part}"));
        self.host.exec(
            "/usr/bin/tar",
            &[
                "--extract",
                "--file",
                packed.to_str().context("Bad path")?,
                "--directory",
                text,
                "--strip-components=1",
                "--no-same-owner",
                &without[0],
                &without[1],
            ],
        )?;
        let (program, npm) = sums(folder)?;
        let whole = Whole {
            program,
            npm,
            used: now().as_secs(),
        };
        self.host.exec("/usr/bin/sync", &["--file-system", text])?;
        // One that is here is damaged. Without its file it does not count from here on.
        there(fs::remove_file(self.about(&new.version)))?;
        remove_folder(&self.program(&new.version))?;
        fs::rename(folder, self.program(&new.version))?;
        File::open(&self.folder)?.sync_all()?;
        host::replace(self.about(&new.version), &serde_json::to_vec(&whole)?, 0o600)
    }
}

/// The SHA-256 of Node.js and of its npm.
fn sums(folder: &Path) -> Result<(String, String)> {
    let npm = fs::canonicalize(folder.join("bin/npm"))?;
    Ok((sha256(&folder.join("bin/node"))?, sha256(&npm)?))
}

/// Removes the versions that no build used for a while, and what a cut left. No build runs meanwhile.
pub fn tidy(folder: &Path) -> Result<()> {
    for path in list(folder)? {
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let version = name.strip_suffix(".json").unwrap_or(name);
        let stays = if name.starts_with("look-") {
            fresh(&path, |look: Look| look.at)
        } else {
            is_node_version(version) && fresh(&folder.join(format!("{version}.json")), |whole: Whole| whole.used)
        };
        if stays {
            continue;
        }
        if fs::symlink_metadata(&path).is_ok_and(|about| about.is_dir()) {
            remove_folder(&path)?;
        } else {
            there(fs::remove_file(&path))?;
        }
    }
    Ok(())
}

/// Whether this file can be read, and its time is not long ago. A clock that was set back removes nothing.
fn fresh<T: serde::de::DeserializeOwned>(path: &Path, time: impl Fn(T) -> u64) -> bool {
    fs::read(path)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .is_some_and(|about| now().as_secs().saturating_sub(time(about)) < UNUSED.as_secs())
}

fn processor() -> Result<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Ok("x64"),
        "aarch64" => Ok("arm64"),
        _ => Err(Error::msg("nodejs.org has no Node.js for this processor")),
    }
}

fn major_of(version: &str) -> &str {
    version.split('.').next().unwrap_or_default()
}

fn reaches(version: &str, least: Option<&str>) -> bool {
    least.is_none_or(|least| numbers(version) >= numbers(least))
}

fn numbers(version: &str) -> Vec<u32> {
    version.split('.').filter_map(|part| part.parse().ok()).collect()
}
