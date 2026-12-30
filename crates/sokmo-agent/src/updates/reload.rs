//! PHP reloads after package installations.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::Path;

use super::*;

/// PHP-FPM starts again up to this many seconds after its reload, when its requests are done.
const FINISH: u64 = 10;

enum PhpUnit {
    Web,
    Worker,
}

impl<H: Host> Updates<'_, H> {
    /// An empty mark (also from an older agent) still needs a scan, and so does one that nobody can read.
    /// After a scan only the named units count, each up to the end of its own installation.
    pub(super) fn take_mark(&self) -> Result<(Option<u64>, BTreeMap<String, u64>)> {
        let seen = self.began.with_extension("seen");
        let mut pending = BTreeMap::new();
        if let Some(began) = modified(&seen)? {
            let scanned = serde_json::from_slice(&fs::read(&seen)?).ok();
            let needs_scan = scanned.is_none();
            pending = scanned.unwrap_or_default();
            let ended = modified(&self.dpkg)?.unwrap_or(u64::MAX);
            // An older agent that ran in between adds its names only here.
            for name in lines(&self.began.with_extension("failed"))? {
                pending.entry(name).or_insert(ended);
            }
            if needs_scan {
                // Two marks before the first scan can be steps of the same installation.
                remove(&self.began)?;
                return Ok((Some(began), pending));
            }
        }
        let began = match fs::rename(&self.began, &seen) {
            Ok(()) => modified(&seen)?,
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        Ok((began, pending))
    }

    fn keep_reloads(&self, pending: &BTreeMap<String, u64>) -> Result<()> {
        let seen = self.began.with_extension("seen");
        let left = self.began.with_extension("failed");
        if pending.is_empty() {
            remove(&left)?;
            return remove(&seen);
        }
        // On rollback the previous agent reads the time of .seen and the plain names in .failed.
        let names: String = pending.keys().map(|name| format!("{name}\n")).collect();
        host::replace(left, names.as_bytes(), 0o600)?;
        host::replace(seen, &serde_json::to_vec(pending)?, 0o600)
    }

    /// Reloads the PHP sites and restarts the PHP workers that still use replaced files, or that started
    /// while dpkg worked. The caller has the lock for a refresh.
    pub(super) fn reload_sites(&self) -> Result<usize> {
        let (began, pending) = self.take_mark()?;
        self.calm()?;
        let old = self.old_units()?.into_iter().filter(|(_, unit)| unit.site);
        let mut names: BTreeSet<_> = old.map(|(name, _)| name).collect();
        let marked = began.is_some() || !pending.is_empty();
        let mut again = BTreeMap::new();
        if marked {
            let ended = modified(&self.dpkg)?.unwrap_or(u64::MAX);
            for (name, is_ready, until) in self.started_since(began, ended, &pending)? {
                if self.php_site_unit(&name)?.is_none() {
                    continue;
                }
                if is_ready {
                    names.insert(name.clone());
                } else {
                    names.remove(&name);
                }
                again.insert(name, until);
            }
            // Another installation can interrupt us at any unit. Save the list before the first reload.
            self.keep_reloads(&again)?;
        }
        let mut failed = Vec::new();
        for name in names {
            // What is left stays for the refresh after this installation.
            self.calm()?;
            let result = match self.php_site_unit(&name)? {
                Some(PhpUnit::Web) => self.host.exec(SYSTEMCTL, &["reload", &name]),
                // It first finishes its job, which can take minutes.
                Some(PhpUnit::Worker) => self.host.exec(SYSTEMCTL, &["--no-block", "try-restart", &name]),
                None => match crate::redis::restart(self.host, &name) {
                    Ok(false) => continue,
                    restarted => restarted.map(|_| String::new()),
                },
            };
            match result {
                Ok(_) => {
                    eprintln!("{name}: uses the new files");
                    if again.remove(&name).is_some() {
                        self.keep_reloads(&again)?;
                    }
                }
                Err(error) => failed.push(format!("{name}: {error:#}")),
            }
        }
        ensure!(
            failed.is_empty(),
            "These did not restart and still run the version from before the update: {}",
            failed.join("; ")
        );
        let sites: BTreeSet<_> = again
            .keys()
            .filter_map(|unit| {
                unit.strip_suffix("-web.service")
                    .or_else(|| unit.split_once("-worker@").map(|(site, _)| site))
            })
            .collect();
        Ok(sites.len())
    }

    /// The units of sites that started or reloaded from this time until dpkg was done, and whether they are
    /// ready, because one that still starts cannot reload. PHP can lack an extension since then, and no file
    /// of theirs was replaced. Those that failed to reload count for as long as they have the process of
    /// that time, because a reload that fails looks like one that worked.
    fn started_since(
        &self,
        began: Option<u64>,
        ended: u64,
        pending: &BTreeMap<String, u64>,
    ) -> Result<Vec<(String, bool, u64)>> {
        let shown = self.host.exec(
            SYSTEMCTL,
            &[
                "show",
                "--timestamp=unix",
                "--property=Id,Slice,ActiveState,StateChangeTimestamp,ActiveEnterTimestamp,ExecMainStartTimestamp",
                "--",
                "*-web.service",
                "*-worker@*.service",
            ],
        )?;
        let started = shown.split("\n\n").filter_map(|block| {
            let field = |name: &str| block.lines().find_map(|line| line.strip_prefix(name));
            let time = |name: &str| field(name)?.parse::<u64>().ok();
            let is_ready = match field("ActiveState=")? {
                "active" | "reloading" => true,
                "activating" => false,
                _ => return None,
            };
            let id = field("Id=")?;
            let changed = time("StateChangeTimestamp=@")?;
            let started = time("ExecMainStartTimestamp=@");
            // PHP reads its extensions at the start of its process, which can be long before it is ready. A
            // reload changes the state once more.
            let at = if !is_ready || time("ActiveEnterTimestamp=@") == Some(changed) {
                started.unwrap_or(changed)
            } else {
                changed
            };
            let until = if began.is_some_and(|began| at.saturating_add(FINISH) >= began && at <= ended) {
                ended
            } else {
                *pending.get(id).filter(|&&until| started.is_none_or(|at| at <= until))?
            };
            (field("Slice=")? == "sokmo-sites.slice").then_some((id.to_owned(), is_ready, until))
        });
        Ok(started.collect())
    }

    /// `None` for a unit of a site in another language: its restart leaves a gap.
    fn php_site_unit(&self, name: &str) -> Result<Option<PhpUnit>> {
        let part = if name.ends_with("-web.service") {
            PhpUnit::Web
        } else if name.contains("-worker@") {
            PhpUnit::Worker
        } else {
            // The scheduler's next run is a new process.
            return Ok(None);
        };
        let file = self.host.config(&format!("/etc/systemd/system/{}", template(name)))?;
        let runs_php = file.is_some_and(|text| {
            text.lines()
                .filter_map(|line| line.strip_prefix("ExecStart="))
                .any(|line| line.contains("/usr/sbin/php-fpm") || line.contains("/usr/bin/php"))
        });
        Ok(runs_php.then_some(part))
    }
}

fn lines(path: &Path) -> Result<BTreeSet<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text.lines().map(str::to_owned).collect()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(error) => Err(error.into()),
    }
}

/// When a file changed last, in seconds since 1970.
fn modified(path: &Path) -> Result<Option<u64>> {
    match fs::metadata(path) {
        Ok(about) => Ok(Some(about.modified()?.duration_since(UNIX_EPOCH)?.as_secs())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}
