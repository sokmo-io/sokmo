//! A new release goes to the PHP that visitors use before they get it, and after a deploy PHP reloads only when it has
//! to. So nobody waits while PHP compiles the release, and nobody waits a second time after a reload.
//!
//! Whatever goes wrong here, the deploy goes on as it did before there was this: PHP compiles the release for the first
//! visitors, and reloads at the end. Only one thing ends it: PHP has older files of the release and does not reload.

use std::time::{Duration, Instant};
use std::{fs, thread};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::SiteTarget;
use sokmo_engine::trial::Trial;

use super::{SYSTEMCTL, now};
use crate::fastcgi::{Page, left};
use crate::host::Host;
use crate::php::cache::{self, Cache};
use crate::protection::files;
use crate::registry::{self, Record};
use crate::system::Tuning;
use crate::{release, updates, usage};

/// The first answer compiles the release. The others show that it is there for every process.
const ASKS: u32 = 3;
/// For everything that PHP does with the release before the switch. It took 0.5 s for a small app.
const PATIENCE: Duration = Duration::from_secs(5);
/// Until PHP is asked again whether it has time. Visitors often come in the same moment.
const PAUSE: Duration = Duration::from_millis(100);
/// Until a PHP that was told to reload says that it started again. It takes about 0.5 s, and longer while requests end.
const RELOAD: Duration = Duration::from_secs(2);

/// What the PHP of a site can know. Without this note nobody can say it.
#[derive(Default, Serialize, Deserialize)]
struct Given {
    /// When PHP started, for `ready`.
    start: u64,
    /// Every release that it can have files of. They stay here until a reload that worked.
    releases: Vec<String>,
    /// The last one, when it answered well.
    ready: Option<String>,
}

/// What a trial says about a release, for the PHP that visitors use.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tried {
    Passed,
    /// Nobody knows whether it answers, so the PHP of the visitors is not asked for it.
    LeftOut,
}

impl From<&Trial> for Tried {
    fn from(trial: &Trial) -> Self {
        match trial {
            Trial::Asked { pages, .. } if !pages.is_empty() && pages.iter().all(|page| page.passed) => Self::Passed,
            _ => Self::LeftOut,
        }
    }
}

/// After the trial and before the switch. It gives `folder` to the live PHP, which goes on with the release of now. The
/// caller has the lock of the site. A release that failed does not get there.
///
/// It is an error only when visitors would surely get older files.
pub fn before_switch(
    host: &impl Host,
    record: &Record,
    site: &SiteTarget,
    (folder, path): (&str, &str),
    trial: Trial,
) -> Result<Trial> {
    if trial.failed().is_none() {
        let php = Php {
            host,
            record,
            site,
            give_up: Instant::now() + PATIENCE,
        };
        php.meet((folder, path), Tried::from(&trial))?;
    }
    Ok(trial)
}

/// The PHP that visitors use, and until when it may be asked.
struct Php<'a, H> {
    host: &'a H,
    record: &'a Record,
    site: &'a SiteTarget,
    give_up: Instant,
}

impl<H: Host> Php<'_, H> {
    fn meet(&self, (folder, path): (&str, &str), tried: Tried) -> Result<()> {
        let live = match release::live(self.host, self.site) {
            Ok(Some(live)) => live,
            // Nobody has a PHP that runs before the first release.
            Ok(None) => return Ok(()),
            Err(error) => {
                forget_note(self.host, self.site.id);
                eprintln!("PHP does not have the release before the switch: {error:#}. Its first visitors wait.");
                return Ok(());
            }
        };
        let note = given(self.host, self.site.id);
        if live == folder {
            // It serves, and its files changed just now. The reload at the end is for that.
            match note {
                Some(note) => drop(save(self.host, self.site.id, &Given { ready: None, ..note })),
                // The file can be there, and readable again at the end.
                None => forget_note(self.host, self.site.id),
            }
            return Ok(());
        }
        let seen = self.look();
        let (start, mut releases): (_, Vec<_>) = match (&seen, note) {
            (Ok((start, cache)), _) => (*start, cache.releases.keys().cloned().collect()),
            (Err(_), Some(note)) => (note.start, note.releases),
            // A list from now on would look complete.
            (Err(_), None) => {
                forget_note(self.host, self.site.id);
                return self.forget(&live, folder, false);
            }
        };
        let knows = releases.iter().any(|one| one == folder);
        releases.retain(|one| *one != live && one != folder);
        releases.extend([live.clone(), folder.to_owned()]);
        let mut note = Given {
            start,
            releases,
            ready: None,
        };
        // Before everything else: PHP can know the release from the first question on, and nothing says "ready" any more
        // when the reload fails.
        let saved = save(self.host, self.site.id, &note);
        if knows {
            return self.forget(&live, folder, true);
        }
        if tried == Tried::LeftOut {
            return Ok(());
        }
        match saved
            .and(seen)
            .and_then(|seen| self.give(&live, (folder, path), &mut note, &seen.1))
        {
            Ok(said) => eprintln!("{said}"),
            Err(error) => {
                eprintln!("PHP does not have the release before the switch: {error:#}. Its first visitors wait.");
            }
        }
        Ok(())
    }

    /// PHP does not look for changed files, so visitors would get the ones of that time. Then the release must not go
    /// live. When nobody can say whether PHP knows it, a reload that fails ends nothing.
    fn forget(&self, live: &str, folder: &str, sure: bool) -> Result<()> {
        let was = self.start(usage::STATUS);
        match super::reload(self.host, self.site) {
            Ok(()) => {
                let did = if self.starts_again(was) {
                    started(self.host, self.site.id, &[live, folder]);
                    "PHP reloaded"
                } else {
                    "PHP has to reload and did not say yet that it did"
                };
                let why = if sure {
                    "it knew"
                } else {
                    "nobody can say whether it knew"
                };
                eprintln!("{did}, because {why} this release from before");
                Ok(())
            }
            // In one line, because the panel reads only the last one.
            Err(error) if sure => Err(anyhow!(
                "PHP has older files of this release and did not reload, so the release cannot go live: {}",
                format!("{error:#}").replace('\n', " ")
            )),
            Err(error) => {
                eprintln!("PHP did not reload before the switch: {error:#}");
                Ok(())
            }
        }
    }

    fn start(&self, limit: Duration) -> Option<u64> {
        usage::fpm(self.host, self.site.slug(), self.record, limit).map(|fpm| fpm.start)
    }

    /// The reload is only a signal, and until PHP gets to it a visitor can still get the older files. `was` is its start
    /// from before. Without that there is nothing to wait for.
    fn starts_again(&self, was: Option<u64>) -> bool {
        let end = Instant::now() + RELOAD;
        while let (Some(was), Ok(left)) = (was, left(end)) {
            if self.start(left.min(usage::STATUS)).is_some_and(|start| start != was) {
                return true;
            }
            thread::sleep(PAUSE);
        }
        false
    }

    /// The answer is for the log of the deploy.
    fn give(&self, live: &str, (folder, path): (&str, &str), note: &mut Given, cache: &Cache) -> Result<String> {
        if let Some(what) = cache.shares() {
            bail!(what);
        }
        self.ask(folder, path)?;
        let compiled = self.compile(live, folder);
        note.ready = Some(folder.into());
        save(self.host, self.site.id, note)?;
        Ok(match compiled {
            Ok(()) => "PHP has the release, so its first visitors do not wait for it".into(),
            // The visitor who needs a file that is missing waits for that one.
            Err(error) => format!("PHP has a part of the release before its visitors: {error:#}"),
        })
    }

    /// One question at a time, and none while visitors need the processes.
    fn ask(&self, folder: &str, path: &str) -> Result<()> {
        let release = format!("{}/releases/{folder}", self.site.base_dir);
        let page = Page {
            domain: &self.site.domain,
            path,
            release: &release,
        };
        for _ in 0..ASKS {
            self.has_room()?;
            let socket = cache::live_socket(self.site.slug());
            let status = self.host.page(&socket, None, &page, left(self.give_up)?)?;
            ensure!(status == 200, "{path} answered {status}");
        }
        Ok(())
    }

    /// The health page needs only a part of an app. The files of the live release that PHP has are those that
    /// visitors use.
    fn compile(&self, live: &str, folder: &str) -> Result<()> {
        let (mut from, mut new) = (0, 0);
        loop {
            self.has_room()?;
            let said = cache::compile(self.host, self.site, (live, folder), from, left(self.give_up)?)?;
            new = said.compiled.max(new);
            from = said.next;
            if said.done {
                if new == 0 {
                    return Ok(());
                }
                // Two files with the same function need a question each.
                (from, new) = (0, 0);
            }
        }
    }

    /// When PHP started, and what it holds since then.
    fn look(&self) -> Result<(u64, Cache)> {
        let start = self.has_room()?;
        // Then every file looks older than PHP, also a new one.
        ensure!(start <= now().as_secs(), "the clock of the server was set back");
        Ok((start, cache::look(self.host, self.site, start, left(self.give_up)?)?))
    }

    fn status(&self) -> Result<Option<usage::Fpm>> {
        let limit = left(self.give_up)?.min(usage::STATUS);
        Ok(usage::fpm(self.host, self.site.slug(), self.record, limit))
    }

    /// Waits until half of the processes are free while one of them answers us. The answer is when PHP started.
    fn has_room(&self) -> Result<u64> {
        let pool = format!("/etc/systemd/system/{}-web.conf", self.site.slug());
        let pool = self.host.config_lossy(&pool)?.unwrap_or_default();
        let most = pool
            .lines()
            .find_map(|line| line.strip_prefix("pm.max_children = ")?.trim().parse::<u64>().ok())
            .context("The pool does not say how many processes PHP has")?;
        ensure!(most > 1, "it has only one process, and visitors need that");
        loop {
            // On a real server one answer did not come within its second, and the reason was not found. One such moment
            // must not cost the visitors a reload.
            let fpm = match self.status()? {
                Some(fpm) => fpm,
                None => self.status()?.context("PHP does not say how busy it is")?,
            };
            if fpm.active.saturating_add(1).saturating_mul(2) <= most {
                return Ok(fpm.start);
            }
            ensure!(
                Instant::now() + PAUSE < self.give_up,
                "{} of its {most} processes are busy with visitors",
                fpm.active
            );
            thread::sleep(PAUSE);
        }
    }
}

/// The last command of a deploy, instead of a reload: PHP goes on when that is safe. `reload` is what
/// `unit <id> reload web` does.
pub fn refresh(host: &impl Host, site: &SiteTarget, reload: impl FnOnce() -> Result<()>) -> Result<()> {
    refresh_within(host, site, PATIENCE, reload)
}

fn refresh_within(
    host: &impl Host,
    site: &SiteTarget,
    patience: Duration,
    reload: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let why = match goes_on(host, site, Instant::now() + patience) {
        Ok(cache) => {
            println!("PHP goes on without a reload: {}", cache.in_words());
            return Ok(());
        }
        Err(why) => why,
    };
    // Before the reload, which can fail.
    if let Some(note) = given(host, site.id) {
        let _ = save(host, site.id, &Given { ready: None, ..note });
    }
    reload()?;
    if let Ok(Some(live)) = release::live(host, site) {
        started(host, site.id, &[&live]);
    }
    println!("PHP reloaded: {why:#}");
    Ok(())
}

/// The error is why it cannot. Whoever is not sure ends here with one too.
fn goes_on(host: &impl Host, site: &SiteTarget, give_up: Instant) -> Result<Cache> {
    let record = registry::one(host, site.id)?.context("the site has no record")?;
    ensure!(
        !files::owes_reload(host, site.id)?,
        "the file that checks uploads changed"
    );
    let live = release::live(host, site)?.context("no release is live")?;
    let given = given(host, site.id).context("it did not have the release before its visitors")?;
    ensure!(
        given.ready.as_ref() == Some(&live),
        "it did not have the release before its visitors"
    );
    let php = Php {
        host,
        record: &record,
        site,
        give_up,
    };
    let (start, cache) = php.look()?;
    ensure!(start == given.start, "it started again during the deploy");
    ensure!(!runs_old_files(host, site)?, "an update brought new files for it");
    let sites = host
        .records()?
        .iter()
        .filter(|record| record.site.php.is_some())
        .count();
    let memory = Tuning::memory(host)? * 1024 * 1024;
    match cache.why_not(&live, memory, u64::try_from(sites)?) {
        Some(why) => bail!(why),
        None => Ok(cache),
    }
}

fn runs_old_files(host: &impl Host, site: &SiteTarget) -> Result<bool> {
    let shown = host.exec(SYSTEMCTL, &["show", "--property=MainPID", "--value", &site.web_unit()])?;
    let pid: u32 = shown.trim().parse()?;
    let maps = fs::read_to_string(host.proc().join(pid.to_string()).join("maps"))?;
    Ok(updates::replaced(&maps).is_some())
}

/// A damaged note counts as none.
fn given(host: &impl Host, id: u64) -> Option<Given> {
    let text = host.config(&registry::given(id)).ok()??;
    serde_json::from_str(&text).ok()
}

/// When it cannot be written, the older one goes: it can say that a release is ready.
fn save(host: &impl Host, id: u64, given: &Given) -> Result<()> {
    let path = registry::given(id);
    host.save(&path, &serde_json::to_vec(given)?)
        .inspect_err(|_| forget_note(host, id))
}

/// Then PHP reloads at the end of a deploy.
fn forget_note(host: &impl Host, id: u64) {
    let _ = host.install(&registry::given(id), None);
}

/// After a reload PHP can know only these.
fn started(host: &impl Host, id: u64, releases: &[&str]) {
    let releases = releases.iter().map(|one| (*one).into()).collect();
    let _ = save(
        host,
        id,
        &Given {
            releases,
            ..Given::default()
        },
    );
}

#[cfg(test)]
mod tests;
