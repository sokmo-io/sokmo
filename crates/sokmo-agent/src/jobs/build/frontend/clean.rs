//! Installs the packages of npm so that they can be kept.
//!
//! npm works in a folder with nothing but the files that decide about the packages, and runs no script. So
//! neither the app nor a package has a hand in what is packed for the next build. Then the folder moves into
//! the app, and the scripts of packages run there, in each build anew. `npm ci` does the same two things, in
//! the same order.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use sokmo_engine::build::{Frontend, Packages};
use sokmo_engine::job::{JobProblem, readable_line};

use super::{GET, INSTALL_ENDS, KEPT, MANAGER, install_problem, with_node};
use crate::host::Host;
use crate::jobs::build::installed::files::lock::missing;
use crate::jobs::build::installed::files::{self, NpmApp};
use crate::jobs::build::installed::steps::Start;
use crate::jobs::build::installed::{NOT_UNPACKED, PACKED, Part, move_into};
use crate::jobs::build::running::{Ended, Place, Running, Tools};
use crate::jobs::build::sandbox::Step;
use crate::jobs::build::{APP, make_for_builds, out_of_memory, text_of};

/// Goes with its step. In an install of before, scripts of packages could write to what npm keeps, and nothing
/// says what npm itself has to be. All other packages have a sum in the lock file.
const OWN_CACHE: &str = "/tmp/npm";

/// For a script that works only while npm installs. The panel takes `npm ci` alone for its own command, and does not
/// save it. With the option, scripts run one after another, and the log has what they say.
const OTHER_WAY: &str = "A script of a package failed. If \"npm ci\" works on your computer, open Settings, Build, and \
     write \"npm ci --foreground-scripts\" for the JavaScript packages. Then npm runs the scripts while it installs.";

/// The step that installs the packages, whichever way it goes.
pub(super) struct Install<'a, H> {
    pub frontend: &'a Frontend,
    pub place: &'a Place<'a, H>,
    pub tools: &'a Tools<'a>,
    /// The exact version of Node.js, and its folder.
    pub node: &'a str,
    pub program: PathBuf,
    pub manager: String,
    pub kept: String,
    pub begun: Instant,
}

impl<H> Install<'_, H> {
    fn step(&self, script: &str, more: &[String], app: String) -> Step {
        let command = ["/bin/bash", "-o", "pipefail", "-c", script, "bash"].map(String::from);
        let command: Vec<_> = command.into_iter().chain(more.iter().cloned()).collect();
        let mut step = self.tools.step(&command, vec![(app, APP)]);
        with_node(&mut step, &self.program, self.frontend.manager);
        step
    }

    fn folders(&self) -> [(String, &'static str); 2] {
        [(self.manager.clone(), MANAGER), (self.kept.clone(), KEPT)]
    }

    /// npm itself, when the app names a version of it.
    fn package(&self) -> [String; 1] {
        let version = self.frontend.manager_version.as_deref();
        [self.frontend.manager.package(version).unwrap_or_default()]
    }
}

impl<H: Host> Running<'_, '_, H> {
    /// `None`: npm, or the other package manager, has to work in the app as always.
    pub(super) fn clean_packages(&mut self, install: &Install<'_, H>) -> Result<Option<Ended>> {
        let place = install.place;
        let npm = match files::npm(&place.folder.join("app"), install.frontend, install.node) {
            Ok(npm) => npm,
            Err(why) => {
                self.told(Part::Frontend, why);
                return Ok(None);
            }
        };
        let mut start = self.start_with(Part::Frontend, &npm.wanted, place)?;
        if let Start::Unpack(packed) = &start {
            let ended = self.unpack(install, text_of(packed))?;
            if self.unpacked(Part::Frontend, &ended) && ended.code == Some(0) {
                return self.scripts(install, ended, &npm.scripts, true).map(Some);
            }
            if self.is_the_end(&ended)? {
                return Ok(Some(ended));
            }
            start = self.start_anew(Part::Frontend, Packages::Unusable, place)?;
        }
        let Start::Install = start else {
            return Ok(None);
        };
        let ended = self.install_alone(install, &npm)?;
        if ended.code == Some(0) {
            let alone = place.folder.join("alone");
            match missing(&alone, &npm.expected) {
                Ok(None) => {
                    let around = (install.tools, place, install.begun);
                    self.pack_installed(Part::Frontend, npm.wanted, &alone, around)?;
                }
                Ok(Some(place)) => self.not_kept(&format!("npm did not install {}", readable_line(place))),
                Err(error) => self.not_kept(&format!("the agent could not look at all of them: {error}")),
            }
            move_into(&place.folder.join("app"), &alone.join(Part::Frontend.folder()))?;
            return self.scripts(install, ended, &npm.scripts, false).map(Some);
        }
        if self.is_the_end(&ended)? {
            return Ok(Some(ended));
        }
        self.say("That did not work with the packages alone, so npm installs them in the app now.");
        Ok(None)
    }

    /// Whether a step without any script ended for a reason that the usual way has too.
    fn is_the_end(&self, ended: &Ended) -> Result<bool> {
        Ok(match ended.code {
            None => true,
            Some(NOT_UNPACKED) => false,
            Some(_) => {
                install_problem(ended) != JobProblem::FrontendPackagesFailed
                    || out_of_memory(self.build.host)?.is_some()
            }
        })
    }

    fn unpack(&mut self, install: &Install<'_, H>, packed: String) -> Result<Ended> {
        let script = format!("package=$1\n{}\n{GET}", Part::Frontend.unpack());
        let mut step = install.step(&script, &install.package(), install.place.app().0);
        step.write.extend(install.folders());
        step.read.push((packed, PACKED.into()));
        self.step_since(install.begun, &step, install.place.sandbox, install.place.watch, &[])
    }

    fn install_alone(&mut self, install: &Install<'_, H>, npm: &NpmApp) -> Result<Ended> {
        let place = install.place;
        let alone = place.folder.join("alone");
        make_for_builds(self.build.host, &alone)?;
        for (name, text) in &npm.files {
            fs::write(alone.join(name), text)?;
        }
        let script = format!(
            "package=$1 kept=$npm_config_cache
export npm_config_cache={OWN_CACHE}
{GET}
export npm_config_cache=$kept
version=$(cd / && npm --version) || {INSTALL_ENDS}
echo \"npm $version\"
echo '$ npm ci'
npm ci --ignore-scripts </dev/null || exit 1"
        );
        let mut step = install.step(&script, &install.package(), text_of(&alone));
        step.write.extend(install.folders());
        self.step_since(install.begun, &step, place.sandbox, place.watch, &[])
    }

    /// Runs the scripts of packages, after a step that went well. When one fails, the build ends: it can have changed
    /// files of the app, and a second try would not begin with the code of the commit.
    fn scripts(&mut self, install: &Install<'_, H>, ended: Ended, names: &[String], are_kept: bool) -> Result<Ended> {
        if names.is_empty() {
            return Ok(ended);
        }
        let script = "echo \"$ npm rebuild $*\"\nnpm rebuild -- \"$@\" </dev/null || exit 1";
        let place = install.place;
        let mut step = install.step(script, names, place.app().0);
        // They have a part in nothing but this build.
        let [(manager, inside), _] = install.folders();
        step.read.push((manager, inside.into()));
        step.environment.retain(|value| !value.starts_with("npm_config_cache="));
        step.environment.push(format!("npm_config_cache={OWN_CACHE}"));
        let ended = self.step_since(install.begun, &step, place.sandbox, place.watch, &[])?;
        if ended.code != Some(0) && are_kept {
            // The packages can be the reason, so the next build gets new ones.
            place.installed.forget(Part::Frontend)?;
        }
        if ended.code != Some(0) && !self.is_the_end(&ended)? {
            self.say(OTHER_WAY);
        }
        Ok(ended)
    }
}
