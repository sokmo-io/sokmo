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
use std::sync::Mutex;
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
    /// Sites left to check for the latest change. Only the count goes to the panel.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pending: BTreeSet<u64>,
    /// The latest record names only the first hundred. A further step needs all their IDs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    extra_stopped: Vec<u64>,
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

#[derive(Default)]
struct Answers {
    yes: BTreeSet<u64>,
    no: BTreeSet<u64>,
    unchecked: BTreeSet<u64>,
}

struct Outcome {
    /// The sites that answered before the change.
    before: BTreeSet<u64>,
    answered: BTreeSet<u64>,
    stopped: BTreeSet<u64>,
    unchecked: BTreeSet<u64>,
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
    asking: Duration,
    clock: &'a (dyn Fn() -> Instant + Sync),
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

impl<'a, H: Host + Sync> Changes<'a, H> {
    pub fn new(host: &'a H) -> Self {
        Self {
            host,
            dpkg: "/var/lib/dpkg/status".into(),
            info: "/var/lib/dpkg/info".into(),
            dpkg_lock: DPKG_LOCK.into(),
            daily_lock: DAILY_LOCK.into(),
            look_lock: LOOK_LOCK.into(),
            lock: LOCK.into(),
            asking: ASKING,
            clock: &Instant::now,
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
            asking: ASKING,
            clock: &Instant::now,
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
        let (sites, missing) = check_sites(self.host)?;
        // Read before the packages: when dpkg writes in between, the next check compares again.
        let (dpkg, boot) = (self.stamp()?, self.boot()?);
        let Some(calm) = state.calm.take() else {
            state.calm = Some(Calm {
                boot,
                dpkg,
                packages: self.packages()?,
                running: self.running()?,
                sites: self
                    .ask(&sites.iter().collect::<Vec<_>>(), (self.clock)() + self.asking)
                    .yes,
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
        let start = (self.clock)();
        let (deadline, give_up) = if restarted {
            (start + self.asking.max(self.after_restart), start + self.after_restart)
        } else {
            (start + self.asking, start + self.after_update)
        };
        if programs.is_empty() && !restarted {
            let mut open: Vec<_> = sites.iter().collect();
            // A slow first site must not keep the same sites waiting on every look.
            if !state.pending.is_empty() {
                open.sort_by_key(|site| !state.pending.contains(&site.id));
            }
            let mut answers = self.ask(&open, deadline);
            for site in &sites {
                if calm.sites.contains(&site.id) && answers.no.contains(&site.id) && self.busy(site) {
                    answers.no.remove(&site.id);
                }
            }
            answers.unchecked.extend(&missing);
            let changed = state.finish(&sites, &answers, now()?);
            let next = Calm {
                boot,
                dpkg,
                packages,
                running: self.running()?,
                sites: Self::remembered(&calm, &sites, answers),
            };
            let same = !changed && next == calm;
            state.calm = Some(next);
            return if same { Ok(()) } else { self.save(&state) };
        }

        let time = now()?;
        let earlier = state.earlier(time, restarted, &missing);
        let mut outcome = self.settle(&calm, earlier.as_ref(), &sites, give_up, deadline)?;
        outcome.unchecked.extend(missing.intersection(&calm.sites));
        let at = if restarted {
            boot.trim_start_matches('@').parse().ok()
        } else {
            unpacked
        };
        let record = ServerChange {
            at: at.unwrap_or(time).min(time),
            checked_at: now()?,
            restarted,
            automatic,
            programs,
            sites: u32::try_from(outcome.answered.len() + outcome.stopped.len())?,
            // With no earlier answer we cannot retry the comparison, but the report is still incomplete.
            unchecked: u32::try_from(outcome.unchecked.len() + missing.difference(&calm.sites).count())?,
            ..ServerChange::default()
        };
        state.record(record, earlier, &outcome, &sites, time);
        let new: Vec<_> = sites.iter().filter(|site| !outcome.before.contains(&site.id)).collect();
        let mut answers = self.ask(&new, deadline);
        answers.yes.extend(outcome.answered);
        answers.no.extend(outcome.stopped);
        answers.unchecked.extend(missing);
        state.calm = Some(Calm {
            boot,
            dpkg,
            packages,
            running: self.running()?,
            sites: Self::remembered(&calm, &sites, answers),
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
        give_up: Instant,
        deadline: Instant,
    ) -> Result<Outcome> {
        let mut before = calm.sites.clone();
        let mut running = calm.running.clone();
        let mut failed = BTreeSet::<u64>::new();
        if let Some(earlier) = earlier {
            failed.extend(&earlier.stopped);
            before.extend(&failed);
            running.extend(earlier.services.iter().map(|service| service.unit.clone()));
        }
        let mut answered = BTreeSet::new();
        loop {
            let open: Vec<&SiteTarget> = sites
                .iter()
                .filter(|site| before.contains(&site.id) && !answered.contains(&site.id))
                .collect();
            let answers = self.ask(&open, deadline);
            answered.extend(answers.yes);
            failed.extend(answers.no);
            failed.retain(|id| !answered.contains(id));
            // Asked again each time: a deploy can begin while this waits.
            let mut stopped: BTreeSet<u64> = open
                .iter()
                .filter(|site| failed.contains(&site.id) && !self.busy(site))
                .map(|site| site.id)
                .collect();
            let services = self.stopped_services(&running, sites, &stopped)?;
            let left = deadline.min(give_up).saturating_duration_since((self.clock)());
            if stopped.is_empty() && services.is_empty() || left.is_zero() {
                // Nobody reaches a site without the web server, also when its own process answers.
                if services.iter().any(|service| service.unit == self.web_server()) {
                    let unreached = sites
                        .iter()
                        .filter(|site| answered.contains(&site.id) && !self.busy(site));
                    stopped.extend(unreached.map(|site| site.id));
                    answered.retain(|id| !stopped.contains(id));
                }
                return Ok(Outcome {
                    unchecked: answers.unchecked.difference(&failed).copied().collect(),
                    before,
                    answered,
                    stopped,
                    services,
                });
            }
            std::thread::sleep(self.pause.min(left));
        }
    }

    fn remembered(calm: &Calm, sites: &[SiteTarget], answers: Answers) -> BTreeSet<u64> {
        let mut answering = answers.yes;
        answering.extend(answers.unchecked.intersection(&calm.sites));
        // Only a confirmed failure takes a current site out of the comparison.
        for site in sites {
            if calm.sites.contains(&site.id) && !answers.no.contains(&site.id) {
                answering.insert(site.id);
            }
        }
        answering
    }

    /// Hand out sites in order and leave each answer in its own place.
    fn ask(&self, sites: &[&SiteTarget], deadline: Instant) -> Answers {
        let mut slots = vec![None; sites.len()];
        let work = Mutex::new(sites.iter().zip(&mut slots));
        let worker = || loop {
            let (site, slot) = {
                let mut work = work.lock().unwrap();
                let Some((site, slot)) = work.next() else { break };
                if (self.clock)() >= deadline {
                    break;
                }
                (site, slot)
            };
            *slot = Some(matches!(look::ask(self.host, site, PAGE), Some(100..500)));
        };
        std::thread::scope(|scope| {
            for _ in 1..sites.len().min(4) {
                if std::thread::Builder::new()
                    .stack_size(256 * 1024)
                    .spawn_scoped(scope, worker)
                    .is_err()
                {
                    break;
                }
            }
            worker();
        });
        let mut answers = Answers::default();
        for (site, slot) in sites.iter().zip(slots) {
            match slot {
                Some(true) => answers.yes.insert(site.id),
                Some(false) => answers.no.insert(site.id),
                None => answers.unchecked.insert(site.id),
            };
        }
        answers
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

impl State {
    /// An older agent kept only the count past the first hundred. Leave that record intact.
    fn earlier(&mut self, time: u64, restarted: bool, missing: &BTreeSet<u64>) -> Option<ServerChange> {
        let mut earlier = self.records.pop_if(|last| {
            !restarted
                && !last.restarted
                && !last
                    .stopped
                    .iter()
                    .chain(&self.extra_stopped)
                    .any(|id| missing.contains(id))
                && time.saturating_sub(last.checked_at) < SAME_CHANGE
                && last.can_finish(time)
                && last.more_stopped as usize == self.extra_stopped.len()
        })?;
        earlier.stopped.append(&mut self.extra_stopped);
        earlier.more_stopped = 0;
        Some(earlier)
    }

    /// A later look can finish the comparison without moving the time of the change.
    fn finish(&mut self, sites: &[SiteTarget], answers: &Answers, time: u64) -> bool {
        let Some(record) = self.records.last_mut() else {
            return false;
        };
        let previous = self.pending.len();
        if previous == 0 {
            return false;
        }
        if !record.can_finish(time) {
            self.pending.clear();
            return true;
        }
        for site in sites.iter().filter(|site| self.pending.contains(&site.id)) {
            if answers.yes.contains(&site.id) {
                record.sites = record.sites.saturating_add(1);
            } else if answers.no.contains(&site.id) {
                record.sites = record.sites.saturating_add(1);
                record.stopped.push(site.id);
            }
        }
        self.pending.retain(|id| answers.unchecked.contains(id));
        limit_stopped(record, &mut self.extra_stopped);
        let checked = previous - self.pending.len();
        record.unchecked = record.unchecked.saturating_sub(checked as u32);
        checked > 0
    }

    fn record(
        &mut self,
        mut record: ServerChange,
        earlier: Option<ServerChange>,
        outcome: &Outcome,
        sites: &[SiteTarget],
        time: u64,
    ) {
        // All was well after the earlier steps, so what stopped now has nothing to do with their packages.
        let breaks = !outcome.stopped.is_empty() || !outcome.services.is_empty();
        let earlier = match earlier {
            Some(earlier) if breaks && earlier.unchecked == 0 && !earlier.lost_something() => {
                self.records.push(earlier);
                None
            }
            earlier => earlier,
        };
        record.id = self.records.last().map_or(0, |last| last.id + 1).max(time);
        if let Some(earlier) = earlier {
            record.id = earlier.id;
            record.at = record.at.min(earlier.at);
            record.automatic &= earlier.automatic;
            record.programs = joined(earlier.programs, record.programs);
            record.more_programs = earlier.more_programs;
        }
        record.programs.sort_by_key(ProgramChange::rank);
        record.more_programs += cut(&mut record.programs, PROGRAMS);
        record.stopped = sites
            .iter()
            .map(|site| site.id)
            .filter(|id| outcome.stopped.contains(id))
            .collect();
        self.extra_stopped.clear();
        limit_stopped(&mut record, &mut self.extra_stopped);
        record.services.clone_from(&outcome.services);
        record.services.truncate(SERVICES);
        self.pending.clear();
        // Every package is at its old version again.
        if record.restarted || !record.programs.is_empty() || !record.stopped.is_empty() {
            if record.can_finish(record.checked_at) {
                self.pending.clone_from(&outcome.unchecked);
            }
            self.records.push(record);
        }
        let oldest = time.saturating_sub(KEPT);
        self.records.retain(|record| record.checked_at >= oldest);
        let extra = self.records.len().saturating_sub(RECORDS);
        self.records.drain(..extra);
    }
}

fn limit_stopped(record: &mut ServerChange, extra: &mut Vec<u64>) {
    if record.stopped.len() > SITES {
        let added = u32::try_from(record.stopped.len() - SITES).unwrap_or(u32::MAX);
        extra.extend(record.stopped.drain(SITES..));
        record.more_stopped = record.more_stopped.saturating_add(added);
    }
}

fn check_sites(host: &impl Host) -> Result<(Vec<SiteTarget>, BTreeSet<u64>)> {
    let mut records = Vec::new();
    let mut missing = BTreeSet::new();
    for (name, entry) in host.entries()? {
        match entry {
            Ok(record) => records.push(record),
            Err(error) => {
                eprintln!("{error}");
                missing.insert(registry::record_id(name.as_ref())?);
            }
        }
    }
    Ok((targets(&records), missing))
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
