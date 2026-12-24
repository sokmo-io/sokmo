//! What systemd does when a web server or a database program stops by itself. It never starts what
//! somebody stopped, masked or turned off.
//!
//! The setup of a new server writes the same files, so that the rule is there before the agent.

use anyhow::Result;
use sokmo_engine::WebServer;

use super::{SYSTEMCTL, change_unit};
use crate::host::Host;

/// It has no data that a try could harm, so it goes on once a minute until its files are right again.
pub(super) const WEB_SERVER: &str =
    "# Managed by Sokmo. It starts again by itself after a crash, never after a stop by a person.
[Unit]
StartLimitIntervalSec=0

[Service]
Restart=on-failure
RestartSec=2
RestartSteps=5
RestartMaxDelaySec=60
# systemd keeps the longer pause for as long as it runs. Once it has started, the next crash waits 2 seconds.
ExecStartPost=-+/usr/bin/systemctl reset-failed %n
";

/// Each start of a database program can repair data, so it ends after about five tries: 2, 4, 8, 15 and 30
/// seconds after the end before. The 10 minutes begin with a start and not with the crash, so a crash near
/// their end gives up to nine.
pub(crate) const DATABASE_LIMIT: &str = "StartLimitIntervalSec=10min
StartLimitBurst=5
";

pub(crate) const DATABASE_PAUSES: &str = "RestartSec=2
RestartSteps=4
RestartMaxDelaySec=30
";

/// systemd counts the starts by people too. Without this the sixth restart in 10 minutes would leave the
/// program stopped.
pub(crate) const STOP_CLEARS_TRIES: &str = r#"# A stop in order is no crash, so the count begins again.
ExecStopPost=-+/bin/sh -c '[ "$$SERVICE_RESULT" != success ] || exec systemctl reset-failed %n'
"#;

/// The same for PostgreSQL, whose crash systemd does not see: the package has `ExecStart=-`.
const POSTGRESQL_STOP: &str = r#"# The package's unit ignores how PostgreSQL itself ended, so this line says it: only 0 is a stop in order.
# After one the count begins again.
ExecStopPost=+/bin/sh -c 'case "$$SERVICE_RESULT $$EXIT_CODE $$EXIT_STATUS" in "success exited 0") systemctl reset-failed %n || true;; "success  ") ;; success*) exit 1;; esac'
# pg_ctlcluster ends with 2 after a crash, and also after a stop by the user postgres.
SuccessExitStatus=2
"#;

pub(super) fn postgresql_text() -> String {
    format!(
        "# Managed by Sokmo. It starts again by itself after a crash, never after a stop by a person.
[Unit]
{DATABASE_LIMIT}
[Service]
Restart=on-failure
{DATABASE_PAUSES}{POSTGRESQL_STOP}# When the memory is full, PostgreSQL repairs the loss of one connection itself. A stop by systemd in the
# middle of that never ends (PostgreSQL 18, seen on both versions of Ubuntu).
OOMPolicy=continue
"
    )
}

/// Every cluster of the server.
pub(super) fn postgresql(host: &impl Host) -> Result<()> {
    write(host, "postgresql@", &postgresql_text())
}

pub(super) fn web_server(host: &impl Host, web_server: WebServer) -> Result<()> {
    write(host, web_server.unit(), WEB_SERVER)
}

fn write(host: &impl Host, unit: &str, text: &str) -> Result<()> {
    let folder = format!("/etc/systemd/system/{unit}.service.d");
    let path = format!("{folder}/50-sokmo-restart.conf");
    if host.config(&path)?.is_none() {
        host.exec("/usr/bin/install", &["-d", "-m", "0755", &folder])?;
        host.check_directory(&folder)?;
    }
    change_unit(host, &path, text)
}

/// Before a start by Sokmo, which would count as one more try. Exit 1: systemd does not know the unit yet.
pub(crate) fn clear_tries(host: &impl Host, unit: &str) -> Result<()> {
    host.run(SYSTEMCTL, &["reset-failed", unit], &[], &[0, 1])?;
    Ok(())
}
