//! What runs as the worker of a site with Horizon, from its processes. It asks neither the app nor its Redis.

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;

use sokmo_engine::horizon::{HorizonStatus, Runs};
use sokmo_engine::{SiteTarget, is_queue_name};

use crate::host::Host;

/// More than any command of Horizon has.
const MOST_WORDS: u64 = 16 * 1024;

/// An app can list any number of queues.
const MOST_QUEUES: usize = 50;

/// `None` for a site without Horizon.
pub fn status(host: &impl Host, site: &SiteTarget) -> Option<HorizonStatus> {
    if !site.workers.horizon {
        return None;
    }
    let mut status = HorizonStatus::default();
    let mut queues = BTreeSet::new();
    let unit = format!("/{}", site.worker_units().first()?);
    for entry in fs::read_dir(host.proc()).ok()?.flatten() {
        // A process can end at any moment.
        let Some(words) = words(&entry.path(), &unit) else {
            continue;
        };
        match words.iter().skip_while(|word| !word.ends_with("artisan")).nth(1) {
            Some(command) if command == "horizon" => status.runs = Runs::Horizon,
            Some(command) if command == "queue:work" => status.runs = Runs::UsualWorker,
            Some(command) if command == "horizon:work" => {
                status.processes += 1;
                let names = words.iter().filter_map(|word| word.strip_prefix("--queue="));
                queues.extend(names.flat_map(|names| names.split(',')).map(str::to_owned));
            }
            _ => {}
        }
    }
    // The app wrote them, so they are only what somebody says.
    status.queues = queues
        .into_iter()
        .filter(|name| is_queue_name(name))
        .take(MOST_QUEUES)
        .collect();
    Some(status)
}

/// The command of a process in this unit.
fn words(process: &Path, unit: &str) -> Option<Vec<String>> {
    let group = fs::read_to_string(process.join("cgroup")).ok()?;
    // Only root can place a process in this slice.
    if !group.trim_end().ends_with(unit) || !group.contains("sokmo-sites.slice/") {
        return None;
    }
    let mut line = Vec::new();
    let file = fs::File::open(process.join("cmdline")).ok()?;
    file.take(MOST_WORDS).read_to_end(&mut line).ok()?;
    let words = line.split(|byte| *byte == 0);
    Some(words.map(|word| String::from_utf8_lossy(word).into_owned()).collect())
}
