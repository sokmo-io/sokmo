//! `site try <id> <folder> <health path>`: a second PHP-FPM answers from a release before any visitor
//! gets it. The live PHP-FPM, `current` and the web server are not touched.
//!
//! The service, its files and their end are those of a change of PHP. So a trial whose agent was killed
//! ends with the next command of the site, and after 2 minutes by itself.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use sokmo_engine::php::room::TRIAL;
use sokmo_engine::target::{parse_release_folder, validate_health_path};
use sokmo_engine::trial::{Trial, TriedPage};
use sokmo_engine::{SiteFiles, SiteTarget};

use super::{
    ANSWER, Host, Page, Record, SYSTEMCTL, SYSTEMD_RUN, end_trial, now, pool_path, trial_args, trial_name, trial_pool,
    trial_socket,
};

const TIMEOUT: &str = "/usr/bin/timeout";
const JOURNALCTL: &str = "/usr/bin/journalctl";

/// How often a page has to answer in a row. The first answer compiles the code, the others do not.
const PASSES: u32 = 3;

/// The kernel ends this one first when the memory of the sites runs out.
const FIRST_TO_GO: &str = "--property=OOMScoreAdjust=1000";

const SITES: &str = "/sys/fs/cgroup/sokmo.slice/sokmo-sites.slice";

/// systemd's own number for "a process of this unit has been killed by the OOM killer".
const KILLED_FOR_MEMORY: &str = "MESSAGE_ID=fe6faa94e7774663a0da52717891d8ef";

/// How many lines of what a release said go into the log of its deploy.
const SAID: usize = 20;

/// More than a whole trial takes: the start, the pages with the last slow answer, and the end.
pub const LONGEST: Duration = Duration::from_secs(120);

pub struct Pace {
    /// Between two good answers.
    pub pause: Duration,
    /// After a bad one.
    pub again: Duration,
    /// How long bad answers may go on. Good ones that are slow have the time of [`ANSWER`] each.
    pub patience: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            pause: Duration::from_millis(300),
            again: Duration::from_secs(2),
            patience: Duration::from_secs(15),
        }
    }
}

/// The caller has the lock of the site, so nobody else ends the trial and no change begins.
pub fn try_release(
    host: &impl Host,
    record: &Record,
    site: &SiteTarget,
    files: &SiteFiles,
    folder: &str,
    paths: &[&str],
    pace: &Pace,
) -> Result<Trial> {
    let version = site.php.context("Only PHP sites can try a release")?;
    let pool = &files.php.as_ref().context("Only PHP sites can try a release")?.pool;
    parse_release_folder(folder)?;
    for path in paths {
        validate_health_path(path)?;
    }
    let free = free_memory(host)?;
    if free < TRIAL {
        return Ok(Trial::NoMemory { free, needed: TRIAL });
    }

    let name = trial_name(site);
    let mut args = trial_args(site, version, &files.web.contents, None)?;
    let program = args.iter().position(|arg| arg == "--").context("No program")?;
    args.insert(program, FIRST_TO_GO.into());
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let since = now().as_secs();
    let written = host.install(&pool_path(&name), Some(&trial_pool(site, &pool.contents)?));
    let (started, errors) = match written.and_then(|()| host.outcome(SYSTEMD_RUN, &args)) {
        Ok(outcome) => outcome,
        Err(error) => (false, format!("Failed to begin: {error:#}")),
    };
    if !started {
        eprintln!("The trial did not start. {}", errors.trim());
        // With this error nothing of ours runs, and the name can be in use by another service.
        if errors.contains("Failed to ") {
            host.install(&pool_path(&name), None)?;
        } else {
            end_trial(host, site, &name)?;
        }
        return Ok(Trial::NotStarted);
    }

    // The name of the unit is the same in every trial. This number is only for this start.
    let unit = site.trial_unit();
    let show = ["show", "--property=InvocationID", "--value", &unit];
    let invocation = host.run(SYSTEMCTL, &show, &[], &[0]).unwrap_or_default();
    let invocation = invocation.trim();
    if invocation.is_empty() {
        // It ended before the first question, so the release did not come to say anything.
        end_trial(host, site, &name)?;
        return Ok(Trial::NotStarted);
    }

    let release = format!("{}/releases/{folder}", site.base_dir);
    let socket = trial_socket(site);
    let mut pages = Vec::new();
    for path in paths {
        let page = Page {
            domain: &site.domain,
            path,
            release: &release,
        };
        let tried = ask(host, &socket, record.uid, &page, pace);
        let passed = tried.passed;
        pages.push(tried);
        if !passed {
            break;
        }
    }
    let failed = pages.iter().any(|page| !page.passed);
    // Both are gone with the service, or are written only now.
    let killed = failed && ran_out_of_memory(host, &unit, invocation, since);
    if failed {
        // On standard error it becomes a part of the deploy's log.
        // PHP itself and an app that logs to standard error both write there: the site's pool says so.
        let said = [
            format!("_UID={}", record.uid),
            format!("_SYSTEMD_INVOCATION_ID={invocation}"),
        ];
        for line in why(&journal(host, &said, since)) {
            eprintln!("{line}");
        }
    }
    // What the release answered matters more. The next command of the site tries this again.
    if let Err(error) = end_trial(host, site, &name) {
        eprintln!("The trial did not end: {error:#}");
    }
    Ok(if killed {
        Trial::OutOfMemory
    } else {
        Trial::Asked { since, pages }
    })
}

/// Whether the kernel ended a process of the trial. Then systemd can have ended the whole service, and the
/// counter is gone with it. The journal still knows, and no app can write as process 1.
fn ran_out_of_memory(host: &impl Host, unit: &str, invocation: &str, since: u64) -> bool {
    let events = host.config(&format!("{SITES}/{unit}/memory.events"));
    let counted = events
        .ok()
        .flatten()
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.strip_prefix("oom_kill "))
        .any(|count| count.trim() != "0");
    // What systemd says about a unit has the number of its start in this field.
    let start = format!("INVOCATION_ID={invocation}");
    counted
        || !journal(host, &["_PID=1".into(), start, KILLED_FOR_MEMORY.into()], since)
            .trim()
            .is_empty()
}

/// Empty also when the journal cannot be read: it only explains what is known already.
fn journal(host: &impl Host, filters: &[String], since: u64) -> String {
    let since = format!("--since=@{since}");
    let mut args = vec![
        "5",
        JOURNALCTL,
        "--no-pager",
        "--quiet",
        "-o",
        "cat",
        "-n",
        "500",
        &since,
    ];
    args.extend(filters.iter().map(String::as_str));
    host.run(TIMEOUT, &args, &[], &[0, 1]).unwrap_or_default()
}

/// The last different lines, without their time, the news of PHP-FPM itself and the steps of a trace. The
/// page was asked several times, and each time it said the same.
pub(super) fn why(said: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = Vec::new();
    // From the end, so that the newest error stays.
    for line in said.lines().rev() {
        let line = match line.strip_prefix('[').and_then(|rest| rest.split_once("] ")) {
            Some((time, text)) if time.starts_with(|first: char| first.is_ascii_digit()) => text,
            _ => line,
        };
        let step = line
            .strip_prefix('#')
            .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_digit()));
        if !(line.trim().is_empty() || step || line.starts_with("NOTICE: ") || lines.contains(&line)) {
            lines.push(line);
        }
        if lines.len() == SAID {
            break;
        }
    }
    lines.reverse();
    lines
}

fn ask(host: &impl Host, socket: &str, owner: u32, page: &Page, pace: &Pace) -> TriedPage {
    let give_up = Instant::now() + pace.patience;
    let mut passes = 0;
    let (status, passed) = loop {
        let status = host.page(socket, Some(owner), page, ANSWER).ok();
        if status == Some(200) {
            passes += 1;
            if passes == PASSES {
                break (status, true);
            }
            std::thread::sleep(pace.pause);
            continue;
        }
        passes = 0;
        if Instant::now() >= give_up {
            break (status, false);
        }
        std::thread::sleep(pace.again);
    };
    TriedPage {
        path: page.path.to_owned(),
        status,
        passed,
    }
}

/// What a new process of a site can still take, in MiB: of the server, and of what all sites together
/// may use.
fn free_memory(host: &impl Host) -> Result<u64> {
    let limit = format!("{SITES}/memory.max");
    let used = format!("{SITES}/memory.stat");
    let mut args = vec!["/proc/meminfo"];
    // The slice comes with the first site that runs.
    if host.exists(&limit)? {
        args.extend([limit.as_str(), used.as_str()]);
    }
    let text = host.exec("/usr/bin/cat", &args)?;
    let number = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
    };
    let server = number("MemAvailable:").context("Missing MemAvailable")? / 1024;
    // The only line with nothing but a number, or `max`.
    let Some(limit) = text.lines().find_map(|line| line.trim().parse::<u64>().ok()) else {
        return Ok(server);
    };
    // The kernel takes the cache of files back.
    let used = number("anon ").unwrap_or(0) + number("shmem ").unwrap_or(0);
    Ok(server.min(limit.saturating_sub(used) / (1024 * 1024)))
}
