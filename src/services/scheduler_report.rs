use std::collections::HashMap;
use std::time::Duration;

use laravel::time::Timestamp;
use sokmo_engine::{OutputStream, Runner, SiteTarget};

use crate::services::commands;

#[derive(Debug)]
pub struct Heartbeat {
    pub last_run_at: Option<Timestamp>,
    pub failed: Option<bool>,
    /// A run is in progress or started within the last three minutes.
    pub ran: bool,
    /// No such run, and the timer has not just started either.
    pub silent: bool,
}

pub async fn read(runner: &dyn Runner, sites: &[SiteTarget], now: Timestamp) -> laravel::Result<Vec<Heartbeat>> {
    let mut running = runner.run(&commands::schedulers(sites)).await?;
    let mut stdout = String::new();
    // Bound the reply even if a server keeps printing until the timeout.
    let limit = sites.len().saturating_mul(1024);
    while let Some(line) = running.next_line().await {
        if line.stream == OutputStream::Stdout {
            if stdout.len().saturating_add(line.text.len()) >= limit {
                return Err(invalid());
            }
            stdout.push_str(&line.text);
            stdout.push('\n');
        }
    }
    let exit = running.wait().await?;
    if !exit.success() {
        return Err(laravel::Error::msg(format!(
            "systemctl show failed ({})",
            exit.describe()
        )));
    }
    parse(&stdout, sites, now)
}

fn parse(stdout: &str, sites: &[SiteTarget], now: Timestamp) -> laravel::Result<Vec<Heartbeat>> {
    let (clock, output) = stdout.split_once('\n').ok_or_else(invalid)?;
    let server_now = seconds(clock)?;
    let mut units = HashMap::new();
    for block in output.split("\n\n") {
        let mut fields = HashMap::new();
        for line in block.lines() {
            let (key, value) = line.split_once('=').ok_or_else(invalid)?;
            if fields.insert(key, value).is_some() {
                return Err(invalid());
            }
        }
        let id = fields.remove("Id").ok_or_else(invalid)?;
        if units.insert(id, fields).is_some() {
            return Err(invalid());
        }
    }

    let mut reports = Vec::new();
    for site in sites {
        let service = units.remove(site.scheduler_unit().as_str()).ok_or_else(invalid)?;
        let timer = units.remove(site.scheduler_timer().as_str()).ok_or_else(invalid)?;
        reports.push(heartbeat(service, timer, server_now, now)?);
    }
    if !units.is_empty() {
        return Err(invalid());
    }
    Ok(reports)
}

type Fields<'a> = HashMap<&'a str, &'a str>;

fn heartbeat(mut service: Fields, mut timer: Fields, server_now: i64, now: Timestamp) -> laravel::Result<Heartbeat> {
    let (state, _) = unit(&mut service, server_now)?;
    let (timer_state, entered) = unit(&mut timer, server_now)?;
    timer.remove("Result");
    let timestamp = service.remove("ExecMainStartTimestamp");
    if state.is_some() && timestamp.is_none() {
        return Err(invalid());
    }
    let start = age(timestamp, server_now)?;
    let status = service.remove("ExecMainStatus").map(number).transpose()?;
    let result = service.remove("Result");
    if !service.is_empty() || !timer.is_empty() || status.is_some_and(|code| code > 255) {
        return Err(invalid());
    }

    let running = state == Some("activating");
    let failed = match state {
        None if start.is_none() => None,
        None => return Err(invalid()),
        Some(_) => {
            let result = result.ok_or_else(invalid)?;
            let status = status.ok_or_else(invalid)?;
            (start.is_some() && !running).then_some(result != "success" || status != 0)
        }
    };
    let active_since = entered.filter(|_| timer_state == Some("active"));
    let recent = |age: Duration| age.as_secs() <= 180;
    let ran = running || start.is_some_and(recent);
    let last_run_at = start.map(|age| now.checked_sub(age)).transpose()?;
    Ok(Heartbeat {
        last_run_at,
        failed,
        ran,
        silent: !ran && !active_since.is_some_and(recent),
    })
}

fn unit<'a>(fields: &mut Fields<'a>, server_now: i64) -> laravel::Result<(Option<&'a str>, Option<Duration>)> {
    let loaded = match fields.remove("LoadState") {
        Some("loaded") => true,
        Some("not-found") => false,
        _ => return Err(invalid()),
    };
    let state = fields.remove("ActiveState");
    let entered = fields.remove("ActiveEnterTimestamp");
    if loaded && (state.is_none() || entered.is_none()) {
        return Err(invalid());
    }
    if let Some(state) = state
        && !matches!(
            state,
            "active"
                | "inactive"
                | "activating"
                | "deactivating"
                | "failed"
                | "reloading"
                | "refreshing"
                | "maintenance"
        )
    {
        return Err(invalid());
    }
    if let Some(result) = fields.get("Result")
        && (result.is_empty() || !result.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'))
    {
        return Err(invalid());
    }
    let entered = age(entered, server_now)?;
    Ok((state.filter(|_| loaded), entered))
}

fn age(value: Option<&str>, server_now: i64) -> laravel::Result<Option<Duration>> {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let at = seconds(value.strip_prefix('@').ok_or_else(invalid)?)?;
    // A unit can start between date and systemctl show.
    let age = server_now - at;
    if age < -5 {
        return Err(invalid());
    }
    Ok(Some(Duration::from_secs(age.max(0) as u64)))
}

fn seconds(value: &str) -> laravel::Result<i64> {
    let seconds = number(value)?;
    Timestamp::from_second(seconds)?;
    Ok(seconds)
}

fn number(value: &str) -> laravel::Result<i64> {
    if !value.bytes().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    value.parse().map_err(|_| invalid())
}

fn invalid() -> laravel::Error {
    laravel::Error::msg("invalid scheduler report")
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "2000\n\
        ActiveEnterTimestamp=@1000\nActiveState=active\nLoadState=loaded\nId=shop-scheduler.timer\nResult=success\n\n\
        Id=shop-scheduler.service\nLoadState=loaded\nActiveState=inactive\nActiveEnterTimestamp=\n\
        Result=success\nExecMainStartTimestamp=@1820\nExecMainStatus=0";

    fn read(output: &str) -> laravel::Result<Heartbeat> {
        let site = SiteTarget {
            id: 42,
            database: "shop".into(),
            user: "shop".into(),
            domain: "shop.example.com".into(),
            base_dir: "/home/shop/shop".into(),
            runtime: sokmo_engine::Runtime::Rust,
            php: None,
            php_settings: Default::default(),
            php_extensions: Default::default(),
            port: 8101,
            health_path: "/up".into(),
            binary_name: "app".into(),
            aliases: vec![],
            www_redirect: false,
            redirects: Vec::new(),
            arrival: Default::default(),
            protection: Default::default(),
            workers: Default::default(),
        };
        let now = Timestamp::from_second(5000)?;
        Ok(parse(output, &[site], now)?.remove(0))
    }

    #[test]
    fn uses_the_newer_of_the_run_and_active_timer_on_the_server_clock() {
        let report = read(REPORT).unwrap();
        assert_eq!(report.last_run_at.unwrap().as_second(), 4820);
        assert_eq!(report.failed, Some(false));
        assert!(!report.silent);

        let old = REPORT.replace("@1820", "@1819");
        assert!(read(&old).unwrap().silent);
        let restarted = old.replace("@1000", "@1999");
        assert!(!read(&restarted).unwrap().silent);
        assert!(
            read(&restarted.replace("State=active", "State=inactive"))
                .unwrap()
                .silent
        );
        assert_eq!(
            read(&REPORT.replace("@1820", "@2001"))
                .unwrap()
                .last_run_at
                .unwrap()
                .as_second(),
            5000
        );
    }

    #[test]
    fn a_long_run_and_a_recently_started_timer_do_not_require_a_finished_run() {
        let running = REPORT.replace("inactive", "activating").replace("@1820", "@1520");
        let report = read(&running).unwrap();
        assert!(!report.silent);
        assert_eq!(report.last_run_at.unwrap().as_second(), 4520);
        assert_eq!(report.failed, None);

        let reboot = REPORT.replace("@1820", "").replace("@1000", "@1995");
        let report = read(&reboot).unwrap();
        assert!(!report.silent);
        assert_eq!(report.last_run_at, None);
        assert_eq!(report.failed, None);
    }

    #[test]
    fn missing_units_have_no_reference() {
        let report = read(
            "2000\nId=shop-scheduler.service\nLoadState=not-found\n\nId=shop-scheduler.timer\nLoadState=not-found",
        )
        .unwrap();
        assert!(report.silent);
        assert_eq!(report.last_run_at, None);
        assert_eq!(report.failed, None);
    }

    #[test]
    fn either_a_bad_result_or_nonzero_status_marks_a_finished_run_failed() {
        for failed in [
            REPORT.replace("Result=success", "Result=timeout"),
            REPORT.replace("Status=0", "Status=1"),
        ] {
            let report = read(&failed).unwrap();
            assert_eq!(report.failed, Some(true));
            assert!(!report.silent);
        }
    }

    #[test]
    fn rejects_invalid_clocks_timestamps_statuses_and_incomplete_or_ambiguous_units() {
        for (from, to) in [
            ("2000", "-1"),
            ("2000", "+2000"),
            ("2000", "9223372036854775807"),
            ("2000", "99999999999999999999999999"),
            ("@1820", "1820"),
            ("@1820", "@-1"),
            ("@1820", "@2006"),
            ("@1820", "@9223372036854775807"),
            ("@1000", "@2006"),
            ("@1000", "@1000.0"),
            ("Status=0", "Status=+0"),
            ("Status=0", "Status=256"),
            ("Status=0", "Status="),
            ("Status=0", "Status=0\nExecMainStatus=1"),
            ("ExecMainStartTimestamp=@1820\n", ""),
            ("LoadState=loaded\n", ""),
            ("ActiveState=active", "ActiveState=unknown"),
            ("\n\n", "\n"),
            ("shop-scheduler.timer", "shop-scheduler.service"),
            ("shop-scheduler.timer", "other.timer"),
            ("Result=success", "Result="),
            ("Id=", "Id:"),
            ("Id=", "Extra=1\nId="),
        ] {
            let output = REPORT.replace(from, to);
            assert!(read(&output).is_err(), "{output}");
        }
        assert!(read("").is_err());
        assert!(read("2000\nId=shop-scheduler.service\nLoadState=not-found").is_err());
    }
}
