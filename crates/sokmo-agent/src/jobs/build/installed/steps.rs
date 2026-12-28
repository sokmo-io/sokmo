//! What both kinds of packages do around their steps.

use std::path::{Path, PathBuf};

use anyhow::Result;
use sokmo_engine::build::Packages;
use sokmo_engine::build::packages::KEPT_INSTALLED;

use super::files::Wanted;
use super::{Installed, Part, stays_inside};
use crate::host::Host;
use crate::jobs::build::running::{Place, Running};
use crate::jobs::build::{MIB, make_for_builds};

/// Packages that are kept when the build ends well.
pub struct Ready {
    part: Part,
    wanted: Wanted,
    /// The folder with the packed file. Only the step that packed them saw it.
    made: PathBuf,
}

impl Ready {
    pub fn is(&self, part: Part) -> bool {
        self.part == part
    }
}

/// What a build begins with.
pub enum Start {
    /// This file has them.
    Unpack(PathBuf),
    /// They are installed anew, and packed into this folder.
    Install(PathBuf),
    /// They are installed as always, and nothing is kept.
    AsAlways,
}

impl<H: Host> Running<'_, '_, H> {
    pub fn say(&self, line: &str) {
        self.log.borrow_mut().say(line);
    }

    /// Where the packages of this part come from. The report says it also when the step fails.
    pub fn told(&mut self, part: Part, packages: Packages) {
        let report = self.report();
        match part {
            Part::Php => report.php_packages = Some(packages),
            Part::Frontend => report.frontend_packages = Some(packages),
        }
    }

    pub fn start_with(&mut self, part: Part, wanted: &Wanted, place: &Place<'_, H>) -> Result<Start> {
        match place.installed.find(part, wanted) {
            Ok(packed) => {
                self.told(part, Packages::Kept);
                self.say(Packages::Kept.message());
                Ok(Start::Unpack(packed))
            }
            Err(Packages::Unusable) => self.start_anew(part, Packages::Unusable, place),
            Err(_) if place.fresh => self.start_anew(part, Packages::Asked, place),
            Err(why) => self.start_anew(part, why, place),
        }
    }

    pub fn start_anew(&mut self, part: Part, why: Packages, place: &Place<'_, H>) -> Result<Start> {
        if why == Packages::Unusable {
            self.say(why.message());
            place.installed.forget(part)?;
        }
        // To keep them can wait, so it takes no room that the build needs.
        if place.watch.lacks(u64::from(KEPT_INSTALLED) * MIB)?.is_some() {
            self.told(part, Packages::DiskSpace);
            return Ok(Start::AsAlways);
        }
        self.told(part, why);
        let made = place.folder.join(format!("keep-{}", part.folder()));
        make_for_builds(self.build.host, &made)?;
        Ok(Start::Install(made))
    }

    /// `folder` is what was packed into `made`.
    pub fn will_keep(&mut self, part: Part, wanted: Wanted, folder: &Path, made: PathBuf) {
        if !stays_inside(folder).unwrap_or(false) {
            self.say("These packages are not kept for the next build, because of a link in them.");
        } else if made.join(super::FILE).exists() {
            self.ready.push(Ready { part, wanted, made });
        }
    }

    /// After a build that ended well. What goes wrong here is no reason to lose the release.
    pub fn keep_installed(&mut self, installed: &Installed) {
        for Ready { part, wanted, made } in std::mem::take(&mut self.ready) {
            if let Err(error) = installed.keep(self.build.host, part, wanted, &made) {
                self.say(&format!("Could not keep the installed packages: {error:#}"));
            }
        }
    }
}
