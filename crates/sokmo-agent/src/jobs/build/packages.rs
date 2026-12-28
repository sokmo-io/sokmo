//! The packages of PHP. Composer gets them without any script or plugin, so `vendor` is clean then: it can be
//! kept for the next build, and Composer looks at what a build got from there like at anything else.

use anyhow::Result;
use sokmo_engine::build::{BuildWork, Packages};
use sokmo_engine::job::JobProblem;
use sokmo_engine::laravel_php::MAX_MISSING;

use super::installed::files::{self, Composer};
use super::installed::steps::Start;
use super::installed::{NEW, NOT_UNPACKED, PACKED, Part};
use super::running::{Ended, Place, Running, Tools};
use super::{DOWNLOAD, KEPT, text_of};
use crate::host::Host;

/// The next step makes the autoloader, from the same files and faster to use.
const LATER: &str = "--no-autoloader";

impl<H: Host> Running<'_, '_, H> {
    pub(super) fn install_packages(
        &mut self,
        work: &BuildWork,
        place: &Place<'_, H>,
        tools: &Tools<'_>,
        composer: &str,
    ) -> Result<Option<JobProblem>> {
        let sign_in = format!("{}\n", work.sign_in.as_deref().unwrap_or_default());
        let ended = match self.clean_vendor(work, place, tools, composer, &sign_in)? {
            Some(ended) => ended,
            None => {
                let step = tools.step(
                    &["/bin/sh", "-c", DOWNLOAD].map(String::from),
                    vec![place.app(), (text_of(place.kept), KEPT)],
                );
                self.step(&step, place.sandbox, place.watch, sign_in.as_bytes())?
            }
        };
        if ended.code == Some(0) {
            return Ok(None);
        }
        self.status.missing = missing(&ended.said);
        Ok(Some(composer_problem(&ended, &self.status.missing)))
    }

    /// Installs them so that they can be kept, or unpacks those that are. `None`: as always, and nothing is kept.
    fn clean_vendor(
        &mut self,
        work: &BuildWork,
        place: &Place<'_, H>,
        tools: &Tools<'_>,
        composer: &str,
        sign_in: &str,
    ) -> Result<Option<Ended>> {
        let composer = Composer {
            php: place.php,
            version: composer,
            sign_in: work.sign_in.as_deref(),
        };
        let wanted = match work.install {
            // It can count on the autoloader of this step.
            Some(_) => Err(Packages::OwnCommand),
            None => files::php(&place.folder.join("app"), &composer),
        };
        let wanted = match wanted {
            Ok(wanted) => wanted,
            Err(why) => {
                self.told(Part::Php, why);
                return Ok(None);
            }
        };
        let mut step = tools.step(&[], vec![place.app(), (text_of(place.kept), KEPT)]);
        let mut start = self.start_with(Part::Php, &wanted, place)?;
        if let Start::Unpack(packed) = &start {
            step.command = shell(format!("{}\n{DOWNLOAD} {LATER}", Part::Php.unpack()));
            step.read.push((text_of(packed), PACKED.into()));
            let ended = self.step(&step, place.sandbox, place.watch, sign_in.as_bytes())?;
            if ended.code != Some(NOT_UNPACKED) {
                return Ok(Some(ended));
            }
            step.read.pop();
            start = self.start_anew(Part::Php, Packages::Unusable, place)?;
        }
        let Start::Install(made) = start else {
            return Ok(None);
        };
        step.write.push((text_of(&made), NEW));
        step.command = shell(format!(
            "rm -rf vendor\n{} {LATER} || exit\n{}",
            DOWNLOAD.replace("exec composer", "composer"),
            Part::Php.pack()
        ));
        let ended = self.step(&step, place.sandbox, place.watch, sign_in.as_bytes())?;
        if ended.code == Some(0) {
            self.will_keep(Part::Php, wanted, &place.folder.join("app/vendor"), made);
        }
        Ok(Some(ended))
    }
}

fn shell(script: String) -> Vec<String> {
    vec!["/bin/bash".into(), "-c".into(), script]
}

/// The extensions that Composer asks for, in its own words: "requires PHP extension ext-gmp * but it is
/// missing from your system", or "requires ext-gmp * -> it is missing from your system".
fn missing(said: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in said.lines().filter(|line| line.contains("missing from your system")) {
        let Some((_, rest)) = line.split_once(" ext-") else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|char| char.is_ascii_lowercase() || char.is_ascii_digit() || matches!(char, '_' | '-'))
            .collect();
        if (1..=32).contains(&name.len()) && !names.contains(&name) && names.len() < MAX_MISSING {
            names.push(name);
        }
    }
    names
}

/// Only what Composer says in so many words. Everything else is for a person who reads the log.
fn composer_problem(ended: &Ended, missing: &[String]) -> JobProblem {
    let says = |words: &[&str]| words.iter().any(|words| ended.said.contains(words));
    if !missing.is_empty() {
        JobProblem::MissingExtensions
    } else if ended.code == Some(4) || says(&["is not present in the lock file", "does not satisfy your constraint"]) {
        JobProblem::LockMismatch
    } else if says(&["your php version ("]) {
        JobProblem::PackagesNeedOtherPhp
    } else if says(&[
        "Missing or incorrect username / password combination",
        "Could not authenticate against",
        "(HTTP 401)",
        "(HTTP 403)",
        "HTTP/2 401",
        "HTTP/2 403",
        "HTTP/1.1 401",
        "HTTP/1.1 403",
    ]) {
        JobProblem::PackageSignIn
    } else if says(&["curl error ", "Could not resolve host"]) {
        JobProblem::PackagesUnreachable
    } else {
        JobProblem::ComposerFailed
    }
}
