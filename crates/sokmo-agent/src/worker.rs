//! `worker ended <unit> <code> <status>`: systemd calls it when a queue worker has ended.
//!
//! systemd waits longer before each start, whatever the reason of the end was. That is right for a worker
//! that crashes. One that did its work and ended on purpose must not wait for it.

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

use crate::SYSTEMCTL;
use crate::host::Host;

/// `queue:work` of Laravel ends with it when it holds more memory than it may after a job.
const TOO_MUCH_MEMORY: &str = "12";

/// A worker that cannot reach its database also ends without an error, at once and each time.
const LONG_ENOUGH: Duration = Duration::from_secs(60);

pub fn execute(host: &impl Host, args: &[&str]) -> Result<()> {
    let ["ended", unit, code, status] = args else {
        bail!("Unknown operation")
    };
    ensure!(is_worker(unit), "Not a queue worker");
    let on_purpose = match (*code, *status) {
        ("exited", TOO_MUCH_MEMORY) => true,
        ("exited", "0") => ran(host, unit)? >= LONG_ENOUGH,
        _ => false,
    };
    if on_purpose {
        // It also sets the counter back that the wait grows with.
        host.exec(SYSTEMCTL, &["reset-failed", unit])?;
    }
    Ok(())
}

/// `<site>-worker@<number>.service`
fn is_worker(unit: &str) -> bool {
    unit.strip_suffix(".service")
        .and_then(|name| name.split_once("-worker@"))
        .is_some_and(|(site, number)| {
            !site.starts_with('-')
                && !site.is_empty()
                && site.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && number.len() == 1
                && number.bytes().all(|b| b.is_ascii_digit())
        })
}

fn ran(host: &impl Host, unit: &str) -> Result<Duration> {
    let times = host.exec(
        SYSTEMCTL,
        &[
            "show",
            "--property=ExecMainStartTimestampMonotonic,ExecMainExitTimestampMonotonic",
            unit,
        ],
    )?;
    let at = |name: &str| -> Result<u64> {
        times
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .and_then(|time| time.parse().ok())
            .with_context(|| format!("No {name}"))
    };
    let (start, end) = (
        at("ExecMainStartTimestampMonotonic")?,
        at("ExecMainExitTimestampMonotonic")?,
    );
    Ok(Duration::from_micros(end.saturating_sub(start)))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    struct Server {
        seconds: u64,
        resets: RefCell<Vec<String>>,
    }

    impl Host for Server {
        fn run(&self, _: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            if let ["reset-failed", unit] = args {
                self.resets.borrow_mut().push((*unit).into());
                return Ok(String::new());
            }
            assert_eq!(args[0], "show");
            // systemd keeps an order of its own.
            Ok(format!(
                "ExecMainExitTimestampMonotonic={}\nExecMainStartTimestampMonotonic=5000000\n",
                5_000_000 + self.seconds * 1_000_000
            ))
        }
    }

    fn starts_soon(seconds: u64, code: &str, status: &str) -> bool {
        let server = Server {
            seconds,
            resets: RefCell::default(),
        };
        execute(&server, &["ended", "app-1-worker@2.service", code, status]).unwrap();
        let resets = server.resets.into_inner();
        assert!(resets.is_empty() || resets == ["app-1-worker@2.service"]);
        !resets.is_empty()
    }

    #[test]
    fn only_a_worker_that_ended_on_purpose_starts_again_soon() {
        for (seconds, code, status, soon) in [
            (3600, "exited", "0", true),
            (60, "exited", "0", true),
            // The database is away: the next worker would end just as fast.
            (1, "exited", "0", false),
            (2, "exited", "12", true),
            (3600, "exited", "1", false),
            (3600, "killed", "KILL", false),
            (3600, "", "", false),
        ] {
            assert_eq!(starts_soon(seconds, code, status), soon, "{seconds} {code} {status}");
        }
    }

    #[test]
    fn it_touches_nothing_but_queue_workers() {
        let server = Server {
            seconds: 3600,
            resets: RefCell::default(),
        };
        for unit in [
            "",
            "ssh.service",
            "app-1-web.service",
            "app-1-worker@.service",
            "app-1-worker@12.service",
            "-worker@1.service",
            "--all-worker@1.service",
            "app_*-worker@1.service",
        ] {
            assert!(execute(&server, &["ended", unit, "exited", "0"]).is_err(), "{unit}");
        }
        assert!(execute(&server, &["ended", "app-1-worker@1.service", "exited"]).is_err());
        assert!(server.resets.borrow().is_empty());
    }
}
