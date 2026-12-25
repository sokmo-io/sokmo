//! The Composer that builds. It is in the agent's own folder, so one that the owner installed stays as it is.

use std::fmt;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Error, Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::build::{ComposerVersions, is_composer_version, newest_composer};
use sokmo_engine::job::JobProblem;

use super::super::now;
use super::sha256;
use crate::host::{self, Host};

const SOURCE: &str = "https://getcomposer.org";
/// The program is about 3 MB.
const LARGEST: &str = "20000000";
/// The list of versions has about 3 KB. A version of curl may not count an answer that does not say its size.
const LONGEST_TEXT: u64 = 1024 * 1024;

/// A build is never further behind the newest version than this.
const LOOK_AFTER: u64 = 24 * 60 * 60;
/// After a look that failed. Many builds in an hour then lose the time only once.
const TRY_AFTER: u64 = 60 * 60;

/// How long the requests may take, in seconds.
struct Patience {
    tries: &'static str,
    /// For the list of versions and for the SHA-256, which are both tiny.
    text: &'static str,
    program: &'static str,
}

/// Nothing can go on without this Composer.
const NEEDED: Patience = Patience {
    tries: "3",
    text: "90",
    program: "90",
};

/// The build has another one to go on with, so it waits for 30 seconds at most, and for 5 when nobody answers.
const EXTRA: Patience = Patience {
    tries: "0",
    text: "5",
    program: "20",
};

/// The last time that a build looked for a newer version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub at: u64,
    pub worked: bool,
}

/// Whether a build looks now. `damaged`: the version that should build cannot.
pub fn looks(last: Option<Look>, now: u64, chosen: bool, damaged: bool) -> bool {
    if chosen && !damaged {
        return false;
    }
    last.is_none_or(|Look { at, worked }| {
        let pause = if worked { LOOK_AFTER } else { TRY_AFTER };
        // The clock was set back when the last look is still to come.
        (worked && damaged) || at > now || now - at >= pause
    })
}

/// In the chain of an error: Composer came, and this server could not keep it.
#[derive(Debug)]
struct NotSaved;

impl fmt::Display for NotSaved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Could not save Composer")
    }
}

pub fn problem(error: &Error) -> JobProblem {
    if error.is::<NotSaved>() {
        JobProblem::ComposerNotSaved
    } else {
        JobProblem::ComposerSource
    }
}

/// For the log of a build, instead of the whole command. What curl itself said is in the journal.
fn no_answer(_: Error) -> Error {
    Error::msg("getcomposer.org gave no answer that can be used")
}

fn request(patience: &Patience, seconds: &'static str) -> [&'static str; 15] {
    [
        "--disable",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--retry",
        patience.tries,
        "--connect-timeout",
        "15",
        "--max-time",
        seconds,
    ]
}

fn higher(version: String, here: Option<&str>) -> String {
    let higher = newest_composer([Some(version.as_str()), here].into_iter().flatten());
    higher.unwrap_or(&version).to_owned()
}

pub struct Composer<'a, H> {
    pub host: &'a H,
    pub folder: PathBuf,
}

impl<H: Host> Composer<'_, H> {
    pub fn program(&self, version: &str) -> PathBuf {
        self.folder.join(format!("{version}.phar"))
    }

    /// The published SHA-256, to see later whether the file is still the same.
    pub fn sum(&self, version: &str) -> PathBuf {
        self.folder.join(format!("{version}.sha256"))
    }

    fn list(&self) -> PathBuf {
        self.folder.join("versions.json")
    }

    fn last_look(&self) -> PathBuf {
        self.folder.join("look.json")
    }

    /// Whether this version is here and is still the published file.
    fn good(&self, version: &str) -> bool {
        is_composer_version(version)
            && fs::read_to_string(self.sum(version))
                .is_ok_and(|sum| sha256(&self.program(version)).is_ok_and(|real| real == sum))
    }

    fn listed(&self) -> Option<ComposerVersions> {
        let list: ComposerVersions = serde_json::from_slice(&fs::read(self.list()).ok()?).ok()?;
        is_composer_version(&list.now).then_some(list)
    }

    /// The versions that are here, when at least one of them can build. When `now` cannot, `before` can.
    pub fn versions(&self) -> Option<ComposerVersions> {
        let Some(mut list) = self.listed() else {
            return self.found();
        };
        list.before = list.before.filter(|version| self.good(version));
        if list.before.is_none() && !self.good(&list.now) {
            // A newer one can be complete here although the power went before the list named it.
            list.before = Some(self.found()?.now);
        }
        Some(list)
    }

    /// Without a list, the files themselves say what is here.
    fn found(&self) -> Option<ComposerVersions> {
        let names = fs::read_dir(&self.folder)
            .ok()?
            .flatten()
            .map(|entry| entry.file_name());
        let versions: Vec<_> = names
            .filter_map(|name| Some(name.to_str()?.strip_suffix(".phar")?.to_owned()))
            .filter(|version| self.good(version))
            .collect();
        let newest = |without: Option<&str>| {
            let others = versions.iter().map(String::as_str);
            newest_composer(others.filter(|version| Some(*version) != without))
        };
        let now = newest(None)?;
        Some(ComposerVersions {
            now: now.to_owned(),
            before: newest(Some(now)).map(String::from),
            chosen: false,
        })
    }

    /// For a build: the version that builds, and what is here. `say` writes in the log.
    pub fn ready(&self, say: &mut dyn FnMut(&str)) -> Result<(String, ComposerVersions)> {
        let listed = self.listed();
        let Some(mut here) = self.versions() else {
            let new = match listed {
                Some(list) => self.look(&list, &NEEDED)?,
                None => self.set(None, None, &mut |_| Ok(()))?,
            };
            return Ok((new.now.clone(), new));
        };
        if listed.is_none() {
            say("The list of Composer versions was not readable and is made again. Builds keep Composer up to date.");
            // The files stay, so the next build can try it again.
            let _ = self.save(&here);
        }
        let damaged = !self.good(&here.now);
        let last = fs::read(self.last_look()).ok();
        let last = last.and_then(|last| serde_json::from_slice(&last).ok());
        if looks(last, now().as_secs(), here.chosen, damaged) {
            let old = here.now.clone();
            match self.look(&here, &EXTRA) {
                Ok(new) if new.now != old => {
                    say(&format!("Composer was brought up to date, from {old} to {}.", new.now));
                    here = new;
                }
                Ok(new) => {
                    if damaged {
                        say(&format!("Composer {old} was damaged on this server and is new again."));
                    }
                    here = new;
                }
                Err(error) => {
                    let what = if damaged {
                        "repair Composer"
                    } else {
                        "look for a newer Composer"
                    };
                    say(&format!("Could not {what}: {error:#}."));
                    // Saving can fail after the new list is in its place.
                    here = self.versions().unwrap_or(here);
                }
            }
        }
        if self.good(&here.now) {
            return Ok((here.now.clone(), here));
        }
        let before = here.before.clone().context("No Composer is left")?;
        say(&format!(
            "Composer {} is damaged on this server. This build uses {before}.",
            here.now
        ));
        Ok((before, here))
    }

    /// Gets a newer version, or again the one that is here or that somebody chose. Never an older one.
    fn look(&self, here: &ComposerVersions, patience: &Patience) -> Result<ComposerVersions> {
        // Before it begins: a look that is cut off did not work either.
        self.looked(false)?;
        let version = if here.chosen {
            Ok(here.now.clone())
        } else {
            // A version that was taken back leaves an older one as the newest.
            self.newest(patience).map(|newest| higher(newest, Some(&here.now)))
        };
        let take = |version| self.take(version, here.chosen, patience, &mut |_| Ok(()));
        let new = version.and_then(take).or_else(|error| {
            // Nothing here can build, and the one from before may still be there to get.
            if here.chosen || self.versions().is_some() {
                return Err(error);
            }
            take(here.now.clone()).map_err(|_| error)
        })?;
        // At worst the next build looks once more.
        let _ = self.looked(true);
        Ok(new)
    }

    fn looked(&self, worked: bool) -> Result<()> {
        let look = Look {
            at: now().as_secs(),
            worked,
        };
        host::replace(self.last_look(), &serde_json::to_vec(&look)?, 0o600).context(NotSaved)
    }

    /// Builds with `wanted` from now on and stays with it, or takes the newest one and keeps it up to date:
    /// `offered` when a person saw that one as the newest. `tell` hears what will be here just before it is, so that
    /// after a cut everybody can see whether it came to that.
    pub fn set(
        &self,
        wanted: Option<&str>,
        offered: Option<&str>,
        tell: &mut dyn FnMut(&ComposerVersions) -> Result<()>,
    ) -> Result<ComposerVersions> {
        let version = if let Some(version) = wanted {
            version.to_owned()
        } else {
            let newest = match offered {
                Some(offered) => offered.to_owned(),
                None => self.newest(&NEEDED)?,
            };
            // A build can have brought a newer one since the person looked, and a version can be taken back.
            let here = self.versions().map(|list| list.now).filter(|now| self.good(now));
            higher(newest, here.as_deref())
        };
        let new = self.take(version, wanted.is_some(), &NEEDED, tell)?;
        if wanted.or(offered).is_none() {
            let _ = self.looked(true);
        }
        Ok(new)
    }

    fn take(
        &self,
        version: String,
        chosen: bool,
        patience: &Patience,
        tell: &mut dyn FnMut(&ComposerVersions) -> Result<()>,
    ) -> Result<ComposerVersions> {
        let known = self.versions();
        if !self.good(&version) {
            self.get(&version, patience)?;
        }
        let before = known.and_then(|known| {
            let others = [Some(known.now), known.before].into_iter().flatten();
            others.into_iter().find(|other| *other != version && self.good(other))
        });
        let next = ComposerVersions {
            now: version,
            before,
            chosen,
        };
        if self.listed().as_ref() == Some(&next) {
            return Ok(next);
        }
        tell(&next).context(NotSaved)?;
        self.save(&next)?;
        // The change is done. What stays behind only takes some room, and goes the next time.
        let _ = self.tidy(&next);
        Ok(next)
    }

    fn save(&self, versions: &ComposerVersions) -> Result<()> {
        let list = self.list();
        let list = list.to_str().context("Bad path")?;
        self.host.save(list, &serde_json::to_vec(versions)?).context(NotSaved)
    }

    fn newest(&self, patience: &Patience) -> Result<String> {
        let list = self.text("/versions", patience)?;
        let list: serde_json::Value = serde_json::from_str(&list)?;
        let versions = list["stable"].as_array().context("No list of versions")?;
        newest_composer(versions.iter().filter_map(|version| version["version"].as_str()))
            .map(String::from)
            .context("No version of Composer 2")
    }

    fn get(&self, version: &str, patience: &Patience) -> Result<()> {
        let new = self.folder.join("new.phar");
        let got = self.download(version, patience, &new);
        if got.is_err() {
            let _ = fs::remove_file(&new);
        }
        got
    }

    fn download(&self, version: &str, patience: &Patience, new: &Path) -> Result<()> {
        let path = format!("/download/{version}/composer.phar");
        let sum = self.text(&format!("{path}.sha256sum"), patience)?;
        let sum = sum.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
        ensure!(
            sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()),
            "No SHA-256 for Composer"
        );
        let to = new.to_str().context("Bad path")?;
        // 23: curl could not write the file.
        let write = ["--output", to, "--max-filesize", LARGEST, "--write-out", "%{exitcode}"];
        let address = format!("{SOURCE}{path}");
        let args = [&request(patience, patience.program)[..], &write, &[&address]].concat();
        let ended = self.host.run("/usr/bin/curl", &args, &[], &[0, 23]);
        if ended.map_err(no_answer)? == "23" {
            return Err(Error::msg(NotSaved));
        }
        ensure!(
            sha256(new).context(NotSaved)? == sum,
            "Composer is not the published file"
        );
        self.keep(version, new, &sum).context(NotSaved)
    }

    /// All of it is on the disk before a list can name it: a power cut must not leave the name of an empty file.
    fn keep(&self, version: &str, new: &Path, sum: &str) -> Result<()> {
        fs::set_permissions(new, Permissions::from_mode(0o755))?;
        File::open(new)?.sync_all()?;
        host::replace(self.sum(version), sum.as_bytes(), 0o600)?;
        fs::rename(new, self.program(version))?;
        File::open(&self.folder)?.sync_all()?;
        Ok(())
    }

    fn text(&self, path: &str, patience: &Patience) -> Result<String> {
        let address = format!("{SOURCE}{path}");
        let args = [&request(patience, patience.text)[..], &[&address]].concat();
        self.host.short("/usr/bin/curl", &args, LONGEST_TEXT).map_err(no_answer)
    }

    /// Only these two stay.
    fn tidy(&self, keep: &ComposerVersions) -> Result<()> {
        let keep: Vec<_> = [Some(&keep.now), keep.before.as_ref()]
            .into_iter()
            .flatten()
            .flat_map(|version| [self.program(version), self.sum(version)])
            .chain([self.list(), self.last_look()])
            .collect();
        for entry in fs::read_dir(&self.folder)? {
            let path = entry?.path();
            if !keep.contains(&path) {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }
}
