//! `remove_redis`, and the Redis of a site that goes. The packages stay, with their own service masked.

use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use sokmo_engine::SiteTarget;
use sokmo_engine::job::JobProblem;
use sokmo_engine::redis;

use super::{Kept, ask, hold, jobs, runs, share_memory, start, tell};
use crate::SYSTEMCTL;
use crate::change;
use crate::host::{self, Host, Lock};
use crate::registry::{self, Record};

/// How long Redis takes no write of the app, while its jobs are counted and it stops. A write waits meanwhile, without
/// an answer. The pause ends by itself, so an app of an agent that was killed goes on.
const PAUSE: Duration = Duration::from_secs(60);

/// For a count. Without a number nothing may go.
const COUNT: Duration = Duration::from_secs(30);

/// Does nothing for a site without a Redis. `only_begun`: only when a removal was cut off there, so that a late request
/// of the panel never takes a newer Redis. `left` gets the number of jobs that keep it.
pub fn remove(host: &impl Host, id: u64, owner: &str, only_begun: bool, left: &mut Option<u64>) -> Result<()> {
    remove_within(host, id, owner, only_begun, left, PAUSE)
}

pub(super) fn remove_within(
    host: &impl Host,
    id: u64,
    owner: &str,
    only_begun: bool,
    left: &mut Option<u64>,
    pause: Duration,
) -> Result<()> {
    let (own, record, site, kept) = hold(host, id, owner, |_, _| Kept::read(host, id))?;
    let Some(kept) = kept else { return Ok(()) };
    let slug = site.slug();
    // Somebody started it again since the mark, so it serves the app and that removal is off.
    let serving = kept.removing && runs(host, slug)? && !runs_for_count(host, slug)?;
    if serving {
        serves(host, id, slug, kept)?;
    }
    let goes_on = kept.removing && !serving;
    if only_begun && !goes_on {
        return Ok(());
    }
    // Its first job was cut off before the unit, or a removal after the data. While there is some it is counted, also
    // after the mark: Redis can have run between two looks.
    let empty = !has_data(host, slug)? && (goes_on || !host.exists(&redis::unit_path(slug))?);
    let all = if empty {
        let all = host::site_locks(host)?;
        // Redis can have run during that wait too, and then its data is back.
        if has_data(host, slug)? {
            serves(host, id, slug, kept)?;
            return Err(JobProblem::RedisInUse.into());
        }
        all
    } else {
        match close(host, &record, slug, left, pause, goes_on) {
            Ok(all) => all,
            Err(error) => {
                let error = change::or(error, JobProblem::NotStarted);
                if goes_on {
                    // Without an answer it serves the app, and the next try leaves it alone.
                    host.install(&count_note(slug), None)?;
                }
                if goes_on && error.downcast_ref() == Some(&JobProblem::RedisInUse) {
                    serves(host, id, slug, kept)?;
                }
                return Err(error);
            }
        }
    };
    if !goes_on {
        // It is empty and down, also when this is cut off.
        let mark = Kept { removing: true, ..kept }.save(host, id);
        if !empty && mark.is_err() {
            serve_again(host, slug, record.uid);
        }
        mark?;
    }
    // Nothing waits since the count, but somebody can start it at any moment.
    if runs(host, slug)? {
        serves(host, id, slug, kept)?;
        return Err(JobProblem::RedisInUse.into());
    }
    take_away(host, id, &site)?;
    drop(all);
    drop(own);
    share_memory(host);
    Ok(())
}

/// systemd makes the folder at each start, also at one that fails because the settings are gone. While they are there, a
/// Redis can just be starting in an empty folder, and take a job a moment later.
fn has_data(host: &impl Host, slug: &str) -> Result<bool> {
    let data = redis::data(slug);
    if host.exists(&redis::config_path(slug))? {
        return host.exists(&data);
    }
    Ok(!host.names(&data)?.is_empty())
}

/// Takes the mark away. The removal had disabled it, so it would not come back after a restart of the server. What was
/// moved away before was counted, and goes.
fn serves(host: &impl Host, id: u64, slug: &str, kept: Kept) -> Result<()> {
    start(host, slug)?;
    let gone = redis::given_up(slug);
    if host.exists(&gone)? {
        delete(host, &gone)?;
    }
    Kept {
        removing: false,
        ..kept
    }
    .save(host, id)
}

/// Stops it for good when it has no jobs. An app that got an `OK` for a job finds it there, or this fails and Redis
/// goes on. So the count and the stop are in one pause. The locks of all sites come before it, and stay until the data
/// is gone: a wait for them after the count would leave time for a start by hand, another job and a stop. systemd
/// forgets a disabled unit that is down, so nothing would tell of that.
fn close(
    host: &impl Host,
    record: &Record,
    slug: &str,
    left: &mut Option<u64>,
    pause: Duration,
    goes_on: bool,
) -> Result<(Lock, Lock)> {
    let down = !runs(host, slug)?;
    start(host, slug)?;
    if goes_on && down {
        host.save(&count_note(slug), started(host, slug)?.as_bytes())?;
    }
    ask(host, slug, record.uid)?;
    // Most often the answer is here already, and no write has to wait.
    no_jobs(host, record, slug, left)?;
    let all = host::site_locks(host)?;
    // Somebody can have started it again during the wait.
    ensure!(!goes_on || runs_for_count(host, slug)?, JobProblem::RedisInUse);
    let process = started(host, slug)?;
    let begun = Instant::now();
    let closed = (|| {
        let millis = pause.as_millis().to_string();
        tell(host, slug, record.uid, &["CLIENT", "PAUSE", &millis, "WRITE"])?;
        no_jobs(host, record, slug, left)?;
        host.exec(SYSTEMCTL, &["stop", &redis::unit(slug)])?;
        ensure!(begun.elapsed() < pause, "Redis took too long to stop");
        // One that crashed came back without the pause.
        ensure!(started(host, slug)? == process, "Redis was started again meanwhile");
        // Otherwise a restart of the server would bring it back after the mark, and nobody counts then.
        host.exec(SYSTEMCTL, &["disable", &redis::unit(slug)]).map(drop)
    })();
    if closed.is_err() {
        serve_again(host, slug, record.uid);
    }
    closed.map(|()| all)
}

fn no_jobs(host: &impl Host, record: &Record, slug: &str, left: &mut Option<u64>) -> Result<()> {
    let count = jobs::all(&jobs::by_queue(
        host,
        &redis::socket(slug),
        record.uid,
        jobs::For::Removal,
        COUNT,
    )?);
    if count > 0 {
        *left = Some(count);
    }
    ensure!(count == 0, JobProblem::RedisInUse);
    Ok(())
}

/// When its process started. systemd remembers it after the end too.
fn started(host: &impl Host, slug: &str) -> Result<String> {
    let args = [
        "show",
        "--property=ExecMainStartTimestampMonotonic",
        "--value",
        &redis::unit(slug),
    ];
    let time = host.exec(SYSTEMCTL, &args)?.trim().to_owned();
    ensure!(
        !matches!(time.as_str(), "" | "0"),
        "systemd does not know when Redis started"
    );
    Ok(time)
}

/// Which start of Redis was only for the count of a removal that goes on. A restart of the server takes it away.
fn count_note(slug: &str) -> String {
    format!("/run/sokmo-{}.count", redis::unit(slug))
}

/// An agent that was killed during that count leaves Redis running. Nobody else wanted it.
fn runs_for_count(host: &impl Host, slug: &str) -> Result<bool> {
    match host.config(&count_note(slug))? {
        Some(note) => Ok(started(host, slug)? == note),
        None => Ok(false),
    }
}

fn serve_again(host: &impl Host, slug: &str, owner: u32) {
    let again = start(host, slug).and_then(|()| tell(host, slug, owner, &["CLIENT", "UNPAUSE"]));
    if let Err(error) = again {
        eprintln!("Redis of {slug} does not serve the app again: {error:#}");
    }
}

fn delete(host: &impl Host, folder: &str) -> Result<()> {
    host.exec("/usr/bin/rm", &["-rf", "--one-file-system", "--", folder])
        .map(drop)
}

/// The unit, the settings and the data. The caller has the locks. A site without a Redis costs one look.
pub fn take_away(host: &impl Host, id: u64, site: &SiteTarget) -> Result<()> {
    if !host.exists(&registry::redis_path(id))? {
        return Ok(());
    }
    let slug = site.slug();
    let (unit, path) = (redis::unit(slug), redis::unit_path(slug));
    if host.exists(&path)? {
        host.exec(SYSTEMCTL, &["disable", "--now", &unit])?;
    } else {
        // systemd can still know it and start it again and again, and each start makes the folder. 5: it does not know it.
        host.run(SYSTEMCTL, &["stop", &unit], &[], &[0, 5])?;
    }
    // In one step, so that a cut leaves data that can be counted, or none.
    let (data, gone) = (redis::data(slug), redis::given_up(slug));
    if host.exists(&data)? {
        if host.exists(&gone)? {
            delete(host, &gone)?;
        }
        host.exec("/usr/bin/mv", &["-T", "--", &data, &gone])?;
    }
    delete(host, &gone)?;
    host.install(&count_note(slug), None)?;
    host.install(&redis::config_path(slug), None)?;
    host.install(&path, None)?;
    host.exec(SYSTEMCTL, &["daemon-reload"])?;
    // 1: systemd has forgotten it already.
    host.run(SYSTEMCTL, &["reset-failed", &unit], &[], &[0, 1])?;
    change::will_share(host)?;
    // Last, because it says that there is something to take away.
    host.install(&registry::redis_path(id), None)
}
