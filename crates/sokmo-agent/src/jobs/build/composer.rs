//! The Composer that builds. It is in the agent's own folder, so one that the owner installed stays as it is.

use std::fmt;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use anyhow::{Context, Error, Result, bail, ensure};
use sokmo_engine::build::{ComposerVersions, is_composer_version};
use sokmo_engine::job::JobProblem;

use super::sha256;
use crate::host::Host;

const SOURCE: &str = "https://getcomposer.org";
/// The program is about 3 MB.
const LARGEST: &str = "20000000";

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

pub struct Composer<'a, H> {
    pub host: &'a H,
    pub folder: PathBuf,
}

impl<H: Host> Composer<'_, H> {
    pub fn program(&self, version: &str) -> PathBuf {
        self.folder.join(format!("{version}.phar"))
    }

    /// The versions that are here, when the one that builds is really there.
    pub fn versions(&self) -> Option<ComposerVersions> {
        let known: ComposerVersions = serde_json::from_slice(&fs::read(self.list()).ok()?).ok()?;
        let here = |version: &String| is_composer_version(version) && self.program(version).is_file();
        here(&known.now).then(|| ComposerVersions {
            before: known.before.filter(here),
            now: known.now,
        })
    }

    /// For a build: what is here, or the newest one.
    pub fn ready(&self) -> Result<ComposerVersions> {
        match self.versions() {
            Some(versions) => Ok(versions),
            None => self.set(None, &mut |_| Ok(())),
        }
    }

    /// Builds with `wanted` from now on, or with the newest one. `tell` hears what will be here just before it is,
    /// so that after a cut everybody can see whether it came to that.
    pub fn set(
        &self,
        wanted: Option<&str>,
        tell: &mut dyn FnMut(&ComposerVersions) -> Result<()>,
    ) -> Result<ComposerVersions> {
        let version = match wanted {
            Some(version) => version.to_owned(),
            None => self.newest()?,
        };
        let known = self.versions();
        if let Some(known) = known.as_ref().filter(|known| known.now == version) {
            return Ok(known.clone());
        }
        if !self.program(&version).is_file() {
            self.get(&version)?;
        }
        let next = ComposerVersions {
            now: version,
            before: known.map(|known| known.now),
        };
        tell(&next).context(NotSaved)?;
        let list = self.list();
        let list = list.to_str().context("Bad path")?;
        self.host.save(list, &serde_json::to_vec(&next)?).context(NotSaved)?;
        // The change is done. What stays behind only takes some room, and goes the next time.
        let _ = self.tidy(&next);
        Ok(next)
    }

    fn list(&self) -> PathBuf {
        self.folder.join("versions.json")
    }

    fn newest(&self) -> Result<String> {
        let list = self.curl("/versions", &[])?;
        let list: serde_json::Value = serde_json::from_str(&list)?;
        let versions = list["stable"].as_array().context("No list of versions")?;
        let number = |version: &str| -> Vec<u32> { version.split('.').filter_map(|part| part.parse().ok()).collect() };
        versions
            .iter()
            .filter_map(|version| version["version"].as_str())
            // The next major version can need other commands.
            .filter(|version| is_composer_version(version) && version.starts_with("2."))
            .max_by_key(|version| number(version))
            .map(String::from)
            .context("No version of Composer 2")
    }

    fn get(&self, version: &str) -> Result<()> {
        let path = format!("/download/{version}/composer.phar");
        let sum = self.curl(&format!("{path}.sha256sum"), &[])?;
        let sum = sum.split_whitespace().next().unwrap_or_default().to_owned();
        ensure!(
            sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()),
            "No SHA-256 for Composer"
        );
        let new = self.folder.join("new.phar");
        let to = new.to_str().context("Bad path")?;
        // 23: curl could not write the file.
        let write = ["--output", to, "--max-filesize", LARGEST, "--write-out", "%{exitcode}"];
        if self.curl(&path, &write)? == "23" {
            return Err(Error::msg(NotSaved));
        }
        if !sha256(&new).context(NotSaved)?.eq_ignore_ascii_case(&sum) {
            fs::remove_file(&new)?;
            bail!("Composer is not the published file");
        }
        fs::set_permissions(&new, Permissions::from_mode(0o755)).context(NotSaved)?;
        fs::rename(&new, self.program(version)).context(NotSaved)
    }

    fn curl(&self, path: &str, more: &[&str]) -> Result<String> {
        let address = format!("{SOURCE}{path}");
        let mut args = vec![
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
            "3",
            "--connect-timeout",
            "15",
            "--max-time",
            "90",
        ];
        args.extend(more);
        args.push(&address);
        self.host.run("/usr/bin/curl", &args, &[], &[0, 23])
    }

    /// Only these two stay.
    fn tidy(&self, keep: &ComposerVersions) -> Result<()> {
        let keep: Vec<_> = [Some(&keep.now), keep.before.as_ref()]
            .into_iter()
            .flatten()
            .map(|version| self.program(version))
            .chain([self.list()])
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
