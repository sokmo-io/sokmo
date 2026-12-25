//! `updates check`: whether every site still answers after packages changed or the server started
//! again, and which services did not come back.
//!
//! The agent keeps how things were the last time all was calm: the packages, the services that ran
//! and the sites that answered. When the present differs, it asks each of those sites and writes one
//! record. So nothing has to run before an update, and a restart in the middle of one is noticed
//! too. The panel reads the records with `updates status`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::SiteTarget;
use sokmo_engine::updates::changes::{ProgramChange, SAME_CHANGE, ServerChange, ServerChanges, StoppedService};

use crate::SYSTEMCTL;
use crate::database::program::{MARIADB, MYSQL};
use crate::host::{self, Host};
use crate::jobs::is_job_unit;
use crate::php::{dpkg_is_busy, while_dpkg_works};
use crate::registry::{self, Record};
use crate::system::{self, timer};
use crate::updates::{DAILY_LOCK, DPKG_LOCK, LOOK_LOCK, is_unnamed, now, template};
use crate::{change as php_change, look};

const STATE: &str = "/var/lib/sokmo/changes.json";
const LOCK: &str = "/run/sokmo-changes.lock";
const DPKG_QUERY: &str = "/usr/bin/dpkg-query";

const RECORDS: usize = 20;
const KEPT: u64 = 90 * 24 * 60 * 60;
const PROGRAMS: usize = 40;
const SITES: usize = 100;
const SERVICES: usize = 20;

/// For all sites together. The ones that were not asked in this time are not judged.
const ASKING: Duration = Duration::from_secs(60);
/// Every app answers this, if only that it has no such page. The panel knows the health page and
/// judges by that one.
const PAGE: &str = "/up";

const SERVICE_PATH: &str = "/etc/systemd/system/sokmo-changes.service";
const SERVICE: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Check the sites after updates and restarts

[Service]
Type=oneshot
ExecStart=/usr/sbin/sokmo-agent updates check
StandardInput=null
Nice=10
TimeoutStartSec=2h
";
const TIMER_NAME: &str = "sokmo-changes.timer";
const TIMER_PATH: &str = "/etc/systemd/system/sokmo-changes.timer";
const TIMER: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Check the sites after a restart, and note every 15 minutes which ones answer

[Timer]
OnBootSec=2min
OnUnitActiveSec=15min
AccuracySec=30s

[Install]
WantedBy=timers.target
";

/// After an update a service has this long to come back, and after a restart of the server longer.
const AFTER_UPDATE: Duration = Duration::from_secs(20);
const AFTER_RESTART: Duration = Duration::from_secs(90);

#[derive(Default, Serialize, Deserialize)]
struct State {
    calm: Option<Calm>,
    #[serde(default)]
    records: Vec<ServerChange>,
}

/// How the server was the last time nothing had changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Calm {
    /// When systemd started, in its own words.
    boot: String,
    /// When dpkg last wrote its list.
    dpkg: String,
    packages: BTreeMap<String, Package>,
    running: BTreeSet<String>,
    sites: BTreeSet<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Package {
    source: String,
    version: String,
}

struct Outcome {
    /// The sites that answered before the change.
    before: BTreeSet<u64>,
    answered: BTreeSet<u64>,
    stopped: BTreeSet<u64>,
    services: Vec<StoppedService>,
}

pub struct Changes<'a, H> {
    host: &'a H,
    dpkg: PathBuf,
    /// `/var/lib/dpkg/info`
    info: PathBuf,
    dpkg_lock: PathBuf,
    daily_lock: PathBuf,
    look_lock: PathBuf,
    lock: PathBuf,
    after_update: Duration,
    after_restart: Duration,
    pause: Duration,
    /// How long dpkg may work.
    patience: Duration,
}

pub fn configure(host: &impl Host) -> Result<()> {
    let files = [(SERVICE_PATH, Some(SERVICE)), (TIMER_PATH, Some(TIMER))];
    timer(host, TIMER_NAME, files, None)
}

impl<'a, H: Host> Changes<'a, H> {
    pub fn new(host: &'a H) -> Self {
        Self {
            host,
            dpkg: "/var/lib/dpkg/status".into(),
            info: "/var/lib/dpkg/info".into(),
            dpkg_lock: DPKG_LOCK.into(),
            daily_lock: DAILY_LOCK.into(),
            look_lock: LOOK_LOCK.into(),
            lock: LOCK.into(),
            after_update: AFTER_UPDATE,
            after_restart: AFTER_RESTART,
            pause: Duration::from_secs(3),
            patience: Duration::from_secs(60 * 60),
        }
    }

    /// For tests: everything is in one folder.
    #[cfg(test)]
    pub fn in_folder(host: &'a H, dir: &std::path::Path, dpkg_lock: PathBuf, patience: Duration) -> Self {
        Self {
            host,
            dpkg: dir.join("status"),
            info: dir.join("info"),
            dpkg_lock,
            daily_lock: dir.join("daily"),
            look_lock: dir.join("look"),
            lock: dir.join("lock"),
            after_update: Duration::from_millis(20),
            after_restart: Duration::from_millis(20),
            pause: Duration::from_millis(1),
            patience,
        }
    }

    fn state(&self) -> Result<State> {
        // An unreadable file costs the list, not the next check.
        Ok(self
            .host
            .config(STATE)?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default())
    }

    /// Whether apt's own daily work goes on. A look at the package sources holds the same lock.
    pub fn daily_work(&self) -> Result<bool> {
        Ok(host::try_lock(&self.daily_lock)?.is_none() && host::try_lock(&self.look_lock)?.is_some())
    }

    /// Waits for dpkg. Whether apt's daily work installs, now that `automatic` said so or while this waits:
    /// the hook of an earlier step may have begun just before the daily work did. An error when dpkg
    /// does not end.
    pub fn wait(&self, mut automatic: bool) -> Result<bool> {
        let ended = while_dpkg_works(&self.dpkg_lock, self.patience, || {
            automatic = automatic || self.daily_work()?;
            Ok(())
        })?;
        ensure!(ended, "dpkg still works after {} minutes", self.patience.as_secs() / 60);
        Ok(automatic)
    }

    /// For the panel. It changes nothing and waits for nothing.
    pub fn status(&self) -> Result<ServerChanges> {
        let state = self.state()?;
        let checking = match &state.calm {
            Some(calm) => dpkg_is_busy(&self.dpkg_lock)? || calm.dpkg != self.stamp()? || calm.boot != self.boot()?,
            None => false,
        };
        Ok(ServerChanges {
            checking,
            records: state.records.into(),
        })
    }

    /// Compares the present with the last calm state. `automatic` is whether the server itself
    /// installed what changed.
    pub fn check(&self, automatic: bool) -> Result<()> {
        let _lock = host::lock(&self.lock)?;
        let automatic = self.wait(automatic)?;
        let mut state = self.state()?;
        let sites = targets(&self.host.records()?);
        // Read before the packages: when dpkg writes in between, the next check compares again.
        let (dpkg, boot) = (self.stamp()?, self.boot()?);
        let Some(calm) = state.calm.take() else {
            state.calm = Some(Calm {
                boot,
                dpkg,
                packages: self.packages()?,
                running: self.running()?,
                sites: self.ask(&sites.iter().collect::<Vec<_>>()).0,
            });
            return self.save(&state);
        };

        let packages = if calm.dpkg == dpkg {
            calm.packages.clone()
        } else {
            self.packages()?
        };
        let (programs, unpacked) = self.compare(&calm.packages, &packages)?;
        let restarted = calm.boot != boot;
        if programs.is_empty() && !restarted {
            let next = Calm {
                boot,
                dpkg,
                packages,
                running: self.running()?,
                sites: self.remembered(&calm, &sites, None),
            };
            let same = next == calm;
            state.calm = Some(next);
            return if same { Ok(()) } else { self.save(&state) };
        }

        let time = now()?;
        // A step of the same run. Its record grows.
        let earlier = state
            .records
            .pop_if(|last| !restarted && !last.restarted && time < last.checked_at + SAME_CHANGE);
        let outcome = self.settle(&calm, earlier.as_ref(), &sites, restarted)?;
        // All was well after the earlier steps, so what stopped now has nothing to do with their packages.
        let breaks = !outcome.stopped.is_empty() || !outcome.services.is_empty();
        let earlier = match earlier {
            Some(earlier) if breaks && !earlier.lost_something() => {
                state.records.push(earlier);
                None
            }
            earlier => earlier,
        };
        let at = if restarted {
            boot.trim_start_matches('@').parse().ok()
        } else {
            unpacked
        };
        let mut record = ServerChange {
            id: state.records.last().map_or(0, |last| last.id + 1).max(time),
            at: at.unwrap_or(time).min(time),
            checked_at: now()?,
            restarted,
            automatic,
            programs,
            sites: u32::try_from(outcome.answered.len() + outcome.stopped.len())?,
            ..ServerChange::default()
        };
        if let Some(earlier) = earlier {
            record.id = earlier.id;
            record.at = record.at.min(earlier.at);
            record.automatic &= earlier.automatic;
            record.programs = joined(earlier.programs, record.programs);
            record.more_programs = earlier.more_programs;
            record.sites = record.sites.max(earlier.sites);
        }
        record.programs.sort_by_key(ProgramChange::rank);
        record.more_programs += cut(&mut record.programs, PROGRAMS);
        record.stopped = outcome.stopped.iter().copied().collect();
        record.more_stopped = cut(&mut record.stopped, SITES);
        record.services.clone_from(&outcome.services);
        record.services.truncate(SERVICES);
        // Every package is at its old version again.
        if restarted || !record.programs.is_empty() || !record.stopped.is_empty() {
            state.records.push(record);
        }
        let oldest = time.saturating_sub(KEPT);
        state.records.retain(|record| record.checked_at >= oldest);
        let extra = state.records.len().saturating_sub(RECORDS);
        state.records.drain(..extra);
        state.calm = Some(Calm {
            boot,
            dpkg,
            packages,
            running: self.running()?,
            sites: self.remembered(&calm, &sites, Some(&outcome)),
        });
        self.save(&state)
    }

    fn save(&self, state: &State) -> Result<()> {
        self.host.save(STATE, &serde_json::to_vec(state)?)
    }

    /// Asks the sites that answered before, until all of them do or the time is over.
    fn settle(
        &self,
        calm: &Calm,
        earlier: Option<&ServerChange>,
        sites: &[SiteTarget],
        restarted: bool,
    ) -> Result<Outcome> {
        let mut before = calm.sites.clone();
        let mut running = calm.running.clone();
        if let Some(earlier) = earlier {
            before.extend(&earlier.stopped);
            running.extend(earlier.services.iter().map(|service| service.unit.clone()));
        }
        let give_up = Instant::now()
            + if restarted {
                self.after_restart
            } else {
                self.after_update
            };
        let mut answered = BTreeSet::new();
        loop {
            let open: Vec<&SiteTarget> = sites
                .iter()
                .filter(|site| before.contains(&site.id) && !answered.contains(&site.id))
                .collect();
            let (yes, no) = self.ask(&open);
            answered.extend(yes);
            // Asked again each time: a deploy can begin while this waits.
            let mut stopped: BTreeSet<u64> = open
                .iter()
                .filter(|site| no.contains(&site.id) && !self.busy(site))
                .map(|site| site.id)
                .collect();
            let services = self.stopped_services(&running, sites, &stopped)?;
            if stopped.is_empty() && services.is_empty() || Instant::now() >= give_up {
                // Nobody reaches a site without the web server, also when its own process answers.
                if services.iter().any(|service| service.unit == self.web_server()) {
                    let unreached = sites
                        .iter()
                        .filter(|site| answered.contains(&site.id) && !self.busy(site));
                    stopped.extend(unreached.map(|site| site.id));
                    answered.retain(|id| !stopped.contains(id));
                }
                return Ok(Outcome {
                    before,
                    answered,
                    stopped,
                    services,
                });
            }
            std::thread::sleep(self.pause);
        }
    }

    /// The sites that answer now, for the next comparison. The ones of `outcome` are not asked again.
    fn remembered(&self, calm: &Calm, sites: &[SiteTarget], outcome: Option<&Outcome>) -> BTreeSet<u64> {
        let known = outcome.map(|outcome| &outcome.before);
        let open: Vec<&SiteTarget> = sites
            .iter()
            .filter(|site| known.is_none_or(|known| !known.contains(&site.id)))
            .collect();
        let (mut answering, _) = self.ask(&open);
        if let Some(outcome) = outcome {
            answering.extend(&outcome.answered);
        }
        // Somebody works on it, so it keeps what was known.
        let silent = sites.iter().filter(|site| !answering.contains(&site.id));
        let busy: Vec<u64> = silent
            .filter(|site| calm.sites.contains(&site.id) && self.busy(site))
            .map(|site| site.id)
            .collect();
        answering.extend(busy);
        answering
    }

    /// Asks each site once on its own socket or port: the ones that answer, and the ones that do not.
    /// The ones it had no time for are in neither.
    fn ask(&self, sites: &[&SiteTarget]) -> (BTreeSet<u64>, BTreeSet<u64>) {
        let give_up = Instant::now() + ASKING;
        let (mut yes, mut no) = (BTreeSet::new(), BTreeSet::new());
        for site in sites {
            if Instant::now() >= give_up {
                break;
            }
            match look::ask(self.host, site, PAGE) {
                Some(100..500) => yes.insert(site.id),
                _ => no.insert(site.id),
            };
        }
        (yes, no)
    }

    /// Somebody works on this site, so its silence says nothing about the server.
    fn busy(&self, site: &SiteTarget) -> bool {
        [registry::creating, registry::removing, registry::changing]
            .iter()
            .any(|marker| self.host.exists(&marker(site.id)).unwrap_or(true))
            || php_change::busy(self.host, site).unwrap_or(true)
    }

    /// The services that ran before and now fail. The web server and the databases count also when
    /// they just stopped; others may end by themselves.
    fn stopped_services(
        &self,
        before: &BTreeSet<String>,
        sites: &[SiteTarget],
        stopped: &BTreeSet<u64>,
    ) -> Result<Vec<StoppedService>> {
        let failing = self.units("failed,auto-restart")?;
        let running = self.running()?;
        let web_server = self.web_server();
        let mut services = Vec::new();
        for unit in before {
            let database = [MYSQL.unit, MARIADB.unit].contains(&unit.as_str()) || unit.starts_with("postgresql@");
            let needed = *unit == web_server || database;
            if !failing.contains(unit) && (!needed || running.contains(unit)) {
                continue;
            }
            let site = sites
                .iter()
                .find(|site| [site.web_unit(), site.worker_template_unit()].contains(&template(unit)));
            // Its site is in the list already.
            if site.is_some_and(|site| stopped.contains(&site.id) && *unit == site.web_unit()) {
                continue;
            }
            services.push(StoppedService {
                unit: unit.clone(),
                site: site.map(|site| site.id),
            });
        }
        services.sort_by_key(|service| (service.unit != web_server, service.site.is_some(), service.unit.clone()));
        Ok(services)
    }

    fn web_server(&self) -> String {
        system::web_server(self.host)
            .map(|server| format!("{}.service", server.unit()))
            .unwrap_or_default()
    }

    fn running(&self) -> Result<BTreeSet<String>> {
        let mut units = self.units("running")?;
        // These come and go with a login, a job or a timer.
        units.retain(|unit| {
            !is_job_unit(unit)
                && !is_unnamed(unit)
                && !["user@", "sokmo-changes.", "sokmo-updates."]
                    .iter()
                    .any(|start| unit.starts_with(start))
        });
        Ok(units)
    }

    fn units(&self, states: &str) -> Result<BTreeSet<String>> {
        let list = self.host.exec(
            SYSTEMCTL,
            &[
                "list-units",
                "--type=service",
                &format!("--state={states}"),
                "--plain",
                "--no-legend",
                "--no-pager",
                "--full",
            ],
        )?;
        Ok(list
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .filter(|unit| unit.ends_with(".service"))
            .map(String::from)
            .collect())
    }

    /// Changes with each start of the server.
    fn boot(&self) -> Result<String> {
        let shown = self.host.exec(
            SYSTEMCTL,
            &["show", "--timestamp=unix", "--property=UserspaceTimestamp"],
        )?;
        let boot = shown.trim().strip_prefix("UserspaceTimestamp=").unwrap_or_default();
        if boot.is_empty() {
            bail!("systemd did not say when the server started");
        }
        Ok(boot.to_owned())
    }

    fn stamp(&self) -> Result<String> {
        let time = fs::metadata(&self.dpkg)
            .and_then(|file| file.modified())
            .context("Cannot read the list of packages")?;
        Ok(time.duration_since(UNIX_EPOCH)?.as_nanos().to_string())
    }

    fn packages(&self) -> Result<BTreeMap<String, Package>> {
        let list = self.host.exec(
            DPKG_QUERY,
            &[
                "-W",
                "-f",
                "${binary:Package}\t${db:Status-Status}\t${source:Package}\t${Version}\n",
            ],
        )?;
        let packages: BTreeMap<String, Package> = list
            .lines()
            .filter_map(|line| {
                let [name, status, source, version] = line.split('\t').collect::<Vec<_>>()[..] else {
                    return None;
                };
                // One that broke while it was set up has its new files in place.
                (!matches!(status, "not-installed" | "config-files") && !version.is_empty()).then(|| {
                    let package = Package {
                        source: source.into(),
                        version: version.into(),
                    };
                    (name.to_owned(), package)
                })
            })
            .collect();
        if packages.is_empty() {
            bail!("dpkg listed no package");
        }
        Ok(packages)
    }

    /// The programs with another version, and when the first of them was unpacked. A new package
    /// replaces nothing, so it is not an update.
    fn compare(
        &self,
        before: &BTreeMap<String, Package>,
        after: &BTreeMap<String, Package>,
    ) -> Result<(Vec<ProgramChange>, Option<u64>)> {
        let mut programs: Vec<ProgramChange> = Vec::new();
        let mut first = None;
        for (name, package) in after {
            let Some(old) = before.get(name).filter(|old| old.version != package.version) else {
                continue;
            };
            let unpacked = fs::metadata(self.info.join(format!("{name}.list")))
                .and_then(|file| file.modified())
                .ok()
                .and_then(|time| Some(time.duration_since(UNIX_EPOCH).ok()?.as_secs()));
            first = [first, unpacked].into_iter().flatten().min();
            match programs.iter_mut().find(|program| program.source == package.source) {
                Some(program) => {
                    program.packages += 1;
                    // Some packages of a source have a version of their own.
                    if *name == package.source {
                        program.from.clone_from(&old.version);
                        program.to.clone_from(&package.version);
                    }
                }
                None => programs.push(ProgramChange {
                    source: package.source.clone(),
                    from: old.version.clone(),
                    to: package.version.clone(),
                    packages: 1,
                }),
            }
        }
        Ok((programs, first))
    }
}

fn targets(records: &[Record]) -> Vec<SiteTarget> {
    records.iter().filter_map(|record| record.site.target().ok()).collect()
}

/// Two steps of one run. A program that both changed keeps its first version as the old one.
fn joined(mut programs: Vec<ProgramChange>, later: Vec<ProgramChange>) -> Vec<ProgramChange> {
    for change in later {
        match programs.iter_mut().find(|program| program.source == change.source) {
            Some(program) => {
                if program.to == change.from {
                    program.packages = program.packages.max(change.packages);
                } else {
                    program.packages += change.packages;
                }
                program.to = change.to;
            }
            None => programs.push(change),
        }
    }
    // It went back to the version from before.
    programs.retain(|program| program.from != program.to);
    programs
}

/// Shortens the list and says how many are gone.
fn cut<T>(list: &mut Vec<T>, most: usize) -> u32 {
    let extra = list.len().saturating_sub(most);
    list.truncate(most);
    u32::try_from(extra).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests;
