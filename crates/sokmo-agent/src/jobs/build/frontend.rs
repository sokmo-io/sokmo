//! The two steps of a build that make the frontend: the JavaScript packages, and the build script.
//!
//! Scripts of packages run while they are installed. Composer has a step without them because it may read a
//! secret. Here no secret is there, and the build script runs the same code a moment later.

use std::fs;
use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use sokmo_engine::build::{Frontend, PackageManager};
use sokmo_engine::job::{JobProblem, JobStep};

use super::running::{Ended, Place, Running, Tools};
use super::sandbox::Step;
use super::{BIN, small, text_of};
use crate::host::Host;
use clean::Install;

mod clean;

const NODE: &str = "/var/build/node";
/// The package manager, when Node.js does not bring it. It is new in each build and never in the release.
const MANAGER: &str = "/var/build/manager";
const KEPT: &str = "/var/build/frontend";

/// How the installing script says that it did not come to the packages.
const NO_MANAGER: i32 = 90;

/// The same in a script.
const INSTALL_ENDS: &str = "exit 90";

/// Gets the package manager `$package`, when it is named.
const GET: &str = r#"if [ -n "$package" ]; then
    echo "Getting $package"
    (cd / && exec npm install --global --prefix /var/build/manager --allow-scripts=pnpm,bun --loglevel=error "$package") || exit 90
    hash -r
fi"#;

/// Installs the packages with [`GET`] in the middle. Its arguments: the package and the command, then the same two
/// for a newer Yarn. The command that somebody wrote comes on standard input. It gets no arguments, and a subshell
/// gives it an exit code of its own.
const CHOOSE: &str = r#"own=$(cat)
package=$1 command=$2
if grep -qs '^__metadata:' yarn.lock; then package=$3 command=$4; fi
set --"#;
const INSTALL: &str = r#"name=${command%% *}
version=$(cd / && "$name" --version) || exit 90
echo "$name $version"
if [ "$name" = yarn ] && [ "${version%%.*}" = 1 ]; then export YARN_CACHE_FOLDER=/var/build/frontend/classic; fi
if [ -n "$own" ]; then command=$own; else echo "$ $command"; fi
(set -e; eval "$command") </dev/null
[ $? = 0 ] || exit 1"#;

/// Reads the values, each with a zero byte behind it and one more after the last, then the command.
const BUILD: &str = r#"while IFS= read -r -d '' value && [ -n "$value" ]; do export "$value"; done
own=$(cat); eval "$own" </dev/null"#;

impl<H: Host> Running<'_, '_, H> {
    /// `None`: the frontend is in `public/build`.
    pub(super) fn frontend(
        &mut self,
        frontend: &Frontend,
        place: &Place<'_, H>,
        tools: &Tools<'_>,
    ) -> Result<Option<JobProblem>> {
        self.begin(JobStep::InstallingFrontend)?;
        let begun = Instant::now();
        let node = self.build.node(place.watch);
        let version = node.ready(&frontend.node, frontend.node_from.as_deref(), &mut |line| {
            self.log.borrow_mut().say(line)
        });
        let version = match version {
            Ok(version) => version,
            Err(error) => {
                self.log.borrow_mut().say(&format!("{error:#}"));
                self.took(begun);
                return Ok(Some(super::node::problem(&error)));
            }
        };
        self.log.borrow_mut().say(&format!("Node.js {version}"));
        let program = node.program(&version);
        self.report().node = Some(version.clone());

        let manager = place.folder.join("manager");
        super::make_for_builds(self.build.host, &manager)?;
        let kept = super::kept::frontend(self.build.root, place.site, frontend.manager);
        let folders = [(text_of(&manager), MANAGER), (text_of(&kept), KEPT)];
        let install = Install {
            frontend,
            place,
            tools,
            node: &version,
            program: program.clone(),
            manager: folders[0].0.clone(),
            kept: folders[1].0.clone(),
            begun,
        };

        // Nobody but its author knows what an own command goes by.
        let lock = if frontend.install.is_some() {
            self.log
                .borrow_mut()
                .say("Running your install command for the frontend");
            None
        } else {
            let lock = lock_file(&place.folder.join("app"), frontend.manager);
            self.report().lock_file = Some(lock.unwrap_or_default().to_owned());
            lock
        };
        let ended = match self.clean_packages(&install)? {
            Some(ended) => ended,
            None => {
                let mut install = tools.step(&install_command(frontend, lock.is_some()), vec![place.app()]);
                with_node(&mut install, &program, frontend.manager);
                install.write.extend(folders.clone());
                let own = frontend.install.as_deref().unwrap_or_default();
                self.step_since(begun, &install, place.sandbox, place.watch, own.as_bytes())?
            }
        };
        if ended.code != Some(0) {
            return Ok(Some(install_problem(&ended)));
        }

        self.begin(JobStep::BuildingFrontend)?;
        // More people read the log than may read the command.
        let line = match frontend.build {
            Some(_) => "Running your build command".to_owned(),
            None => format!("$ {}", frontend.manager.build()),
        };
        self.log.borrow_mut().say(&line);
        let mut build = tools.step(&build_command(), vec![place.app()]);
        with_node(&mut build, &program, frontend.manager);
        build.environment.extend(small::values(self.build.host, &version)?);
        // The code of the app changes nothing that the next build uses.
        build
            .read
            .extend(folders.map(|(outside, inside)| (outside, inside.to_owned())));
        let ended = self.step(&build, place.sandbox, place.watch, input(frontend).as_bytes())?;
        Ok((ended.code != Some(0)).then(|| build_problem(&ended)))
    }
}

pub(super) fn build_command() -> [String; 6] {
    ["/bin/bash", "-e", "-o", "pipefail", "-c", BUILD].map(String::from)
}

/// With what [`INSTALL`] reads. A `yarn.lock` says itself which Yarn made it, and nobody outside the step
/// reads it.
pub(super) fn install_command(frontend: &Frontend, locked: bool) -> Vec<String> {
    let manager = frontend.manager;
    let version = frontend.manager_version.as_deref();
    let newer = match (manager, version) {
        (PackageManager::Yarn, None) => Some("4"),
        _ => version,
    };
    let two = |version: Option<&str>| {
        [
            manager.package(version).unwrap_or_default(),
            manager.install(version, locked).to_owned(),
        ]
    };
    let script = [CHOOSE, GET, INSTALL].join("\n");
    ["/bin/bash", "-o", "pipefail", "-c", &script, "bash"]
        .map(String::from)
        .into_iter()
        .chain(two(version))
        .chain(two(newer))
        .collect()
}

/// The lock file that is there before anything is installed. This runs as root, so a link counts only when it
/// stays in the app.
fn lock_file(app: &Path, manager: PackageManager) -> Option<&'static str> {
    let app = fs::canonicalize(app).ok()?;
    let is_there =
        |file: &str| fs::canonicalize(app.join(file)).is_ok_and(|file| file.starts_with(&app) && file.is_file());
    manager.lock_files().iter().copied().find(|file| is_there(file))
}

/// What [`BUILD`] reads.
pub(super) fn input(frontend: &Frontend) -> String {
    let values = frontend.values.iter();
    let mut input: String = values.map(|(name, value)| format!("{name}={value}\0")).collect();
    input.push('\0');
    input.push_str(frontend.build.as_deref().unwrap_or(frontend.manager.build()));
    input
}

fn with_node(step: &mut Step, program: &Path, manager: PackageManager) {
    step.read.push((text_of(program), NODE.to_owned()));
    step.environment.retain(|value| !value.starts_with("PATH="));
    step.environment.extend([
        format!("PATH={MANAGER}/bin:{NODE}/bin:{BIN}:/usr/bin:/bin"),
        "CI=true".into(),
        format!("npm_config_cache={KEPT}"),
        // The log of npm would say everything twice, and in the second step it could not write one.
        "npm_config_logs_max=0".into(),
        "npm_config_update_notifier=false".into(),
        "npm_config_fund=false".into(),
        "npm_config_audit=false".into(),
        format!("YARN_GLOBAL_FOLDER={KEPT}/yarn"),
        "YARN_ENABLE_TELEMETRY=0".into(),
        // Each of its workers takes memory of its own. With the usual number, Yarn 4 does not end in 1 GB.
        "YARN_TASK_POOL_CONCURRENCY=2".into(),
        "YARN_NETWORK_CONCURRENCY=10".into(),
        format!("BUN_INSTALL_CACHE_DIR={KEPT}/bun"),
    ]);
    if manager == PackageManager::Pnpm {
        // It reads the first one up to version 10, and the second one from 11 on. npm warns about the first.
        let names = ["npm_config_store_dir", "pnpm_config_store_dir"];
        step.environment
            .extend(names.map(|name| format!("{name}={KEPT}/store")));
    }
}

/// Only what the programs say in so many words. Everything else is for a person who reads the log.
fn install_problem(ended: &Ended) -> JobProblem {
    let says = |words: &[&str]| words.iter().any(|words| ended.said.contains(words));
    if let Some(problem) = node_problem(ended) {
        problem
    } else if says(&[
        // npm and Bun
        "can only install packages when your package.json and package-lock.json",
        "lockfile had changes, but lockfile is frozen",
        // pnpm
        "ERR_PNPM_OUTDATED_LOCKFILE",
        // Yarn 1, and newer ones
        "Your lockfile needs to be updated",
        "YN0028",
    ]) {
        JobProblem::FrontendLockMismatch
    } else if says(&[
        "npm error code E401",
        "npm error code E403",
        "npm ERR! code E401",
        "npm ERR! code E403",
        "ERR_PNPM_FETCH_401",
        "ERR_PNPM_FETCH_403",
        "YN0041",
        "Response Code: 401",
        "Response Code: 403",
        "returned a 401",
        "returned a 403",
    ]) || ended.said.lines().any(refused_by_bun)
    {
        JobProblem::FrontendSignIn
    } else if says(&[
        "ENOTFOUND",
        "EAI_AGAIN",
        "ECONNREFUSED",
        "ECONNRESET",
        "ETIMEDOUT",
        "dns error",
        "DNSResolveFailed",
        "ConnectionRefused",
    ]) {
        JobProblem::PackagesUnreachable
    } else if ended.code == Some(NO_MANAGER) {
        JobProblem::PackageManagerFailed
    } else {
        JobProblem::FrontendPackagesFailed
    }
}

/// "error: GET https://… - 401"
fn refused_by_bun(line: &str) -> bool {
    line.starts_with("error: GET http") && (line.ends_with(" - 401") || line.ends_with(" - 403"))
}

fn build_problem(ended: &Ended) -> JobProblem {
    node_problem(ended).unwrap_or(JobProblem::FrontendFailed)
}

/// What Node.js itself says in both steps.
fn node_problem(ended: &Ended) -> Option<JobProblem> {
    if ended.said.contains("libatomic.so.1: cannot open shared object file") {
        Some(JobProblem::NodeLibrary)
    } else if ended.said.contains("JavaScript heap out of memory") {
        // It takes a part of the limit for itself and ends before the kernel ends it.
        Some(JobProblem::MemoryLimit)
    } else {
        None
    }
}
