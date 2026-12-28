//! What both kinds of packages do around their steps.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use sokmo_engine::build::Packages;
use sokmo_engine::build::packages::KEPT_INSTALLED;

use super::files::Wanted;
use super::{FILE, Installed, NEW, NOT_UNPACKED, Part, stays_inside};
use crate::host::Host;
use crate::jobs::build::running::{Ended, Place, Running, Tools};
use crate::jobs::build::{APP, MIB, make_for_builds, remove_folder, text_of};

/// Packages that are kept when the build ends well.
pub struct Ready {
    part: Part,
    wanted: Wanted,
    /// The folder with the packed file. Only the step that packed them saw it.
    made: PathBuf,
}

const NO_ROOM: &str = "the disk has too little room";

/// What a build begins with.
pub enum Start {
    /// This file has them.
    Unpack(PathBuf),
    /// They are installed anew, in a way that lets them be packed.
    Install,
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
            Ok(packed) => Ok(Start::Unpack(packed)),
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
        if has_no_room(place)? {
            self.told(part, Packages::DiskSpace);
            return Ok(Start::AsAlways);
        }
        self.told(part, why);
        Ok(Start::Install)
    }

    /// Whether the step came past unpacking. Only then does anybody hear that kept packages were used.
    pub fn unpacked(&mut self, part: Part, ended: &Ended) -> bool {
        if ended.code == Some(NOT_UNPACKED) {
            return false;
        }
        if ended.code.is_some() {
            self.told(part, Packages::Kept);
        }
        true
    }

    /// Packs the packages in `folder` for the next build, before anything else can change them. It is never a reason
    /// for this build to fail.
    pub fn pack_installed(
        &mut self,
        part: Part,
        wanted: Wanted,
        folder: &Path,
        (tools, place, begun): (&Tools<'_>, &Place<'_, H>, Instant),
    ) -> Result<()> {
        if !stays_inside(&folder.join(part.folder())).unwrap_or(false) {
            self.not_kept("of a link in them");
            return Ok(());
        }
        // The install took some of it.
        if has_no_room(place)? {
            self.not_kept(NO_ROOM);
            return Ok(());
        }
        let made = place.folder.join(format!("keep-{}", part.folder()));
        make_for_builds(self.build.host, &made)?;
        let command = ["/bin/bash", "-c", &part.pack()].map(String::from);
        let mut step = tools.step(&command, vec![(text_of(&made), NEW)]);
        step.read.push((text_of(folder), APP.into()));
        // A disk that gets short now ends this step, and not the build.
        let watch = place.watch.apart();
        let ended = self.step_since(begun, &step, place.sandbox, &watch, &[])?;
        if ended.code == Some(0) && made.join(FILE).exists() {
            place.watch.can_go(made.clone());
            self.ready.push(Ready { part, wanted, made });
            return Ok(());
        }
        remove_folder(&made)?;
        if watch.short.get().is_some() {
            self.not_kept(NO_ROOM);
        }
        Ok(())
    }

    pub fn not_kept(&self, why: &str) {
        self.say(&format!(
            "These packages are not kept for the next build, because {why}."
        ));
    }

    /// After a build that ended well. What goes wrong here is no reason to lose the release.
    pub fn keep_installed(&mut self, installed: &Installed) {
        for Ready { part, wanted, made } in std::mem::take(&mut self.ready) {
            if !made.exists() {
                self.not_kept(NO_ROOM);
            } else if let Err(error) = installed.keep(self.build.host, part, wanted, &made) {
                self.say(&format!("Could not keep the installed packages: {error:#}"));
            }
        }
    }
}

/// To keep packages can wait, so it takes no room that the build needs.
fn has_no_room<H: Host>(place: &Place<'_, H>) -> Result<bool> {
    Ok(place.watch.lacks(u64::from(KEPT_INSTALLED) * MIB)?.is_some())
}
