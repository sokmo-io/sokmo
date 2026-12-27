//! One build from its first look at the disk to the packed release, step by step.

use std::cell::{Cell, RefCell};
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use sokmo_engine::build::{BuildReport, BuildWork, BuiltRelease, INSTALL, StepTime};
use sokmo_engine::job::{JobProblem, JobStatus, JobStep};
use sokmo_engine::laravel_php::MAX_MISSING;

use super::log::Log;
use super::sandbox::{self, Sandbox, Step};
use super::{
    APP, BIN, Build, COMMAND, COMPOSER, DISK_RESERVE, DOWNLOAD, DROP_PACKAGES, KEPT, MIB, OUT, PACK, Php, RELEASE,
    Short, Watch, code, composer, give, kept, make_for_builds, needs, out_of_memory, plain_file, remove_folder, sha256,
    short, text_of,
};
use crate::host::Host;

pub(super) struct Running<'a, 'b, H> {
    pub build: &'a Build<'b, H>,
    pub status: &'a mut JobStatus,
    pub log: RefCell<Log>,
}

/// Where the steps of one build work.
pub(super) struct Place<'a, H> {
    pub site: u64,
    pub php: &'a Php,
    pub sandbox: &'a Sandbox,
    pub watch: &'a Watch<'a, H>,
    /// The folder of this build, with `app`, `bin` and `out` in it.
    pub folder: &'a Path,
    /// What Composer keeps for the site.
    pub kept: &'a Path,
}

impl<H> Place<'_, H> {
    /// The code, for a step that writes to it.
    pub fn app(&self) -> (String, &'static str) {
        (text_of(&self.folder.join("app")), APP)
    }
}

/// PHP and Composer, as every step after the code has them.
pub(super) struct Tools<'a> {
    php: &'a Php,
    bin: String,
    composer: String,
}

impl Tools<'_> {
    pub fn step(&self, command: &[String], write: Vec<(String, &'static str)>) -> Step {
        let mut step = Step {
            write,
            read: vec![(self.bin.clone(), BIN.into()), (self.composer.clone(), COMPOSER.into())],
            environment: [
                format!("PATH={BIN}:/usr/bin:/bin"),
                "HOME=/tmp/home".into(),
                "COMPOSER_HOME=/tmp/composer".into(),
                format!("COMPOSER_CACHE_DIR={KEPT}"),
                "COMPOSER_MEMORY_LIMIT=-1".into(),
                // Composer wraps its errors at the width of the terminal.
                "COLUMNS=2000".into(),
                "LC_ALL=C.UTF-8".into(),
            ]
            .to_vec(),
            folder: APP,
            command: command.to_vec(),
        };
        step.php(self.php.version, self.php.extensions.as_deref());
        step
    }
}

/// What a step said, as far as the reason for its end needs it.
pub(super) struct Ended {
    pub code: Option<i32>,
    pub said: String,
}

impl<H: Host> Running<'_, '_, H> {
    pub fn all(&mut self, work: &BuildWork) -> Result<Option<JobProblem>> {
        let (host, root) = (self.build.host, self.build.root);
        let Some(php) = self.build.php(work)? else {
            return Ok(Some(JobProblem::SiteChanged));
        };

        // Nothing is touched before the server has room for all of it.
        let needs = needs(work);
        let room = host.room(&root.to_string_lossy())?;
        let reserve = (room.size / 10).clamp(DISK_RESERVE.0, DISK_RESERVE.1);
        if let Some(short) = short(&room, reserve + needs.disk, needs.files) {
            return Ok(Some(self.disk(short)));
        }
        let (memory, swap) = self.build.memory()?;
        // A smaller limit than the last build used can be what somebody wants to try.
        let needed = work.used_mib.unwrap_or(needs.memory).min(self.build.limits.memory_mib);
        let report = self.status.build.get_or_insert_default();
        if memory + swap < needed {
            report.free_mib = Some(memory + swap);
            report.needed_mib = Some(needed);
            return Ok(Some(JobProblem::ServerMemory));
        }

        let kept = root.join("packages").join(work.site.to_string());
        let frontend = work.frontend.as_ref();
        let frontend = frontend.map(|frontend| kept::frontend(root, work.site, frontend.manager));
        if !kept.is_dir() || frontend.is_some_and(|kept| !kept.is_dir()) {
            // It was there at the start, and goes with the site.
            return Ok(Some(JobProblem::SiteChanged));
        }
        let uid = sandbox::user(host)?;
        let folder = self.build.work();
        fs::create_dir(&folder)?;
        fs::create_dir(folder.join("bin"))?;
        for part in ["app", "out"] {
            make_for_builds(host, &folder.join(part))?;
        }
        std::os::unix::fs::symlink(format!("/usr/bin/php{}", php.version), folder.join("bin/php"))?;
        std::os::unix::fs::symlink(COMPOSER, folder.join("bin/composer"))?;

        let sandbox = Sandbox::open(
            host,
            uid,
            self.build.unit.clone(),
            (memory, swap),
            self.build.limits.file_mib,
        )?;
        let watch = Watch {
            host,
            folder: root.to_string_lossy().into_owned(),
            reserve,
            peak: Cell::new(0),
            short: Cell::new(None),
        };
        let place = Place {
            site: work.site,
            php: &php,
            sandbox: &sandbox,
            watch: &watch,
            folder: &folder,
            kept: &kept,
        };
        let problem = self.steps(work, &place)?;
        if let Some(short) = watch.short.get() {
            return Ok(Some(self.disk(short)));
        }
        if problem.is_some()
            && let Some(own_limit) = out_of_memory(host)?
        {
            let limit = self.build.limits.memory_mib;
            if own_limit && memory + swap >= limit {
                self.report().peak_mib = limit;
                return Ok(Some(JobProblem::MemoryLimit));
            }
            // It had less than its limit, because the server had no more to give.
            let report = self.report();
            report.free_mib = Some(memory + swap);
            report.needed_mib = Some(limit);
            return Ok(Some(JobProblem::ServerMemory));
        }
        Ok(problem)
    }

    fn steps(&mut self, work: &BuildWork, place: &Place<'_, H>) -> Result<Option<JobProblem>> {
        if let Some(problem) = self.get_code(work, place)? {
            return Ok(Some(problem));
        }
        self.begin(JobStep::InstallingPackages)?;
        let composer = match self.get_composer(place)? {
            Ok(program) => program,
            Err(problem) => return Ok(Some(problem)),
        };
        let tools = Tools {
            php: place.php,
            bin: text_of(&place.folder.join("bin")),
            composer,
        };
        if let Some(problem) = self.install_packages(work, place, &tools)? {
            return Ok(Some(problem));
        }
        if let Some(problem) = self.prepare_app(work, place, &tools)? {
            return Ok(Some(problem));
        }
        // After the packages of PHP: the build script of a starter kit runs `php artisan`.
        if let Some(frontend) = &work.frontend
            && let Some(problem) = self.frontend(frontend, place, &tools)?
        {
            return Ok(Some(problem));
        }
        self.pack(work, place, &tools)
    }

    fn get_code(&mut self, work: &BuildWork, place: &Place<'_, H>) -> Result<Option<JobProblem>> {
        self.begin(JobStep::GettingCode)?;
        let mut command = ["/usr/sbin/sokmo-agent", "build", "fetch"].map(String::from).to_vec();
        if work.frontend.is_some() {
            command.push("frontend".into());
        }
        let fetch = Step {
            write: vec![place.app()],
            folder: APP,
            command,
            ..Step::default()
        };
        let settings = code::settings(&work.code);
        let ended = self.step(&fetch, place.sandbox, place.watch, settings.as_bytes())?;
        Ok((ended.code != Some(0)).then(|| code::problem(ended.code)))
    }

    /// The path of the Composer that builds.
    fn get_composer(&mut self, place: &Place<'_, H>) -> Result<Result<String, JobProblem>> {
        let ready = self.build.composer().ready(&mut |line| self.log.borrow_mut().say(line));
        let (version, versions) = match ready {
            Ok(ready) => ready,
            Err(error) => {
                self.log.borrow_mut().say(&format!("{error:#}"));
                return Ok(Err(composer::problem(&error)));
            }
        };
        let line = format!("Composer {version}, PHP {}", place.php.version);
        self.log.borrow_mut().say(&line);
        let program = text_of(&self.build.composer().program(&version));
        self.report().composer = Some(version);
        self.status.composer = Some(versions);
        // A build that is cut off from now on still says it. With a full disk, the next step names the reason.
        let _ = self.build.jobs.write(self.status);
        Ok(Ok(program))
    }

    fn install_packages(
        &mut self,
        work: &BuildWork,
        place: &Place<'_, H>,
        tools: &Tools<'_>,
    ) -> Result<Option<JobProblem>> {
        let download = tools.step(
            &["/bin/sh", "-c", DOWNLOAD].map(String::from),
            vec![place.app(), (text_of(place.kept), KEPT)],
        );
        let sign_in = format!("{}\n", work.sign_in.as_deref().unwrap_or_default());
        let ended = self.step(&download, place.sandbox, place.watch, sign_in.as_bytes())?;
        if ended.code == Some(0) {
            return Ok(None);
        }
        self.status.missing = missing(&ended.said);
        Ok(Some(composer_problem(&ended, &self.status.missing)))
    }

    fn prepare_app(&mut self, work: &BuildWork, place: &Place<'_, H>, tools: &Tools<'_>) -> Result<Option<JobProblem>> {
        self.begin(JobStep::PreparingApp)?;
        let own = work.install.as_deref().unwrap_or(INSTALL);
        // More people read the log than may read the command, and it can hold a password.
        let line = match work.install {
            Some(_) => "Running your install command".to_owned(),
            None => format!("$ {INSTALL}"),
        };
        self.log.borrow_mut().say(&line);
        let mut prepare = tools.step(
            &["/bin/bash", "-e", "-o", "pipefail", "-c", COMMAND].map(String::from),
            vec![place.app()],
        );
        // Only the packages themselves, and nobody can change them for the next build. The rest that Composer
        // keeps can hold an address of a private repository.
        let files = place.kept.join("files");
        if fs::symlink_metadata(&files).is_ok_and(|about| about.is_dir()) {
            prepare.read.push((text_of(&files), format!("{KEPT}/files")));
        }
        prepare.environment.push("COMPOSER_CACHE_READ_ONLY=1".into());
        let ended = self.step(&prepare, place.sandbox, place.watch, own.as_bytes())?;
        Ok((ended.code != Some(0)).then_some(JobProblem::BuildCommandFailed))
    }

    fn pack(&mut self, work: &BuildWork, place: &Place<'_, H>, tools: &Tools<'_>) -> Result<Option<JobProblem>> {
        self.begin(JobStep::PackingRelease)?;
        let script = match work.frontend {
            // What Yarn keeps beside the app can be larger than the app.
            Some(_) => PACK
                .replace("! -name node_modules", "! -name node_modules ! -name .yarn")
                .replace("\nfind . ", &format!("\n{DROP_PACKAGES}find . ")),
            None => PACK.to_owned(),
        };
        let shell = ["/bin/bash", "-o", "pipefail", "-c", &script].map(String::from);
        let pack = tools.step(&shell, vec![place.app(), (text_of(&place.folder.join("out")), OUT)]);
        let ended = self.step(&pack, place.sandbox, place.watch, &[])?;
        if ended.code != Some(0) {
            return Ok(Some(JobProblem::ReleaseIncomplete));
        }
        let version = ended.said.lines().last().and_then(|line| line.strip_prefix("PHP "));
        self.report().php = version.map(|version| version.chars().take(20).collect());
        // Nothing of the build runs any more, so nobody can swap the file or write to it.
        sandbox::stop(self.build.host)?;
        let release = self.release(&place.folder.join("out").join(RELEASE))?;
        let line = format!("The release has {} KB.", release.bytes / 1000);
        self.log.borrow_mut().say(&line);
        // The deploy copies it before it unpacks it. The code is still here, about as large as it is then.
        if !place.watch.is_short(release.bytes)? {
            self.report().release = Some(release);
        }
        Ok(None)
    }

    fn disk(&mut self, short: Short) -> JobProblem {
        match short {
            Short::Bytes(space) => {
                self.status.space = Some(space);
                JobProblem::DiskSpace
            }
            Short::Files { needed, free } => {
                let line = format!("The disk can take {free} more files, and a build needs {needed}.");
                self.log.borrow_mut().say(&line);
                JobProblem::DiskFiles
            }
        }
    }

    fn release(&self, made: &Path) -> Result<BuiltRelease> {
        let ready = self.build.root.join("ready").join(self.build.id);
        remove_folder(&ready)?;
        fs::create_dir(&ready)?;
        let file = plain_file(made)?;
        give(self.build.host, made, "root")?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        file.sync_all()?;
        // On the same disk, so it takes no room for a second time.
        let ready = ready.join(RELEASE);
        fs::rename(made, &ready)?;
        Ok(BuiltRelease {
            sha256: sha256(&ready)?,
            bytes: file.metadata()?.len(),
        })
    }

    pub fn report(&mut self) -> &mut BuildReport {
        self.status.build.get_or_insert_default()
    }

    pub fn begin(&mut self, step: JobStep) -> Result<()> {
        self.status.step = step;
        self.log.borrow_mut().step(step);
        self.build.jobs.write(self.status)
    }

    pub fn step(&mut self, step: &Step, sandbox: &Sandbox, watch: &Watch<'_, H>, input: &[u8]) -> Result<Ended> {
        self.step_since(Instant::now(), step, sandbox, watch, input)
    }

    /// Writes how long the step took that ends now.
    pub fn took(&mut self, begun: Instant) {
        let step = self.status.step;
        let ms = u64::try_from(begun.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.report().steps.push(StepTime { step, ms });
    }

    /// For a step that began before its program, because something had to be got for it.
    pub fn step_since(
        &mut self,
        begun: Instant,
        step: &Step,
        sandbox: &Sandbox,
        watch: &Watch<'_, H>,
        input: &[u8],
    ) -> Result<Ended> {
        if watch.is_short(0)? {
            return Ok(Ended {
                code: None,
                said: String::new(),
            });
        }
        let said = RefCell::new(String::new());
        let hear = |line: Option<&str>| match line {
            Some(line) => {
                self.log.borrow_mut().say(line);
                let mut said = said.borrow_mut();
                // The reasons that are known stand at the end, and all of them fit.
                if said.len() > 256 * 1024 {
                    let middle = said.len() / 2;
                    let cut = (middle..said.len()).find(|at| said.is_char_boundary(*at)).unwrap_or(0);
                    said.drain(..cut);
                }
                said.push_str(line);
                said.push('\n');
            }
            None => watch.look(),
        };
        let code = step.run(self.build.host, sandbox, input, &hear)?;
        self.took(begun);
        let peak = u32::try_from(watch.peak.get().div_ceil(MIB)).unwrap_or(u32::MAX);
        let report = self.report();
        report.peak_mib = report.peak_mib.max(peak);
        // Also a step that ended well is the last one then. A full disk takes no status before the clean-up.
        let short = watch.is_short(0)?;
        let written = self.build.jobs.write(self.status);
        if !short {
            written?;
        }
        Ok(Ended {
            code: code.filter(|_| !short),
            said: said.into_inner(),
        })
    }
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
