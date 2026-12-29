//! The notices for each event, in plain words.

use std::time::Duration;

use laravel::str::Uuid;
use laravel::time::Timestamp;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::protection::Check;
use sokmo_engine::{DomainTrouble, ProvisionOutcome};

use crate::actions::domain_way::Told;
use crate::actions::panel_updates;
use crate::actions::server_changes;
use crate::actions::site_protection::thousands;
use crate::actions::what_changed::WhatChanged;
use crate::models::{DatabaseMonitor, LostService, ProtectionAlert, Server, ServerChange, Site, SiteStatus};
use crate::notifications::{Ended, EventType, Fact, Message, Notice, Severity, notify_quietly, panel_url, truncate};
use crate::services::release_signature::SecurityFix;

pub fn environment_failure(site: &Site, reason: &str) -> Notice {
    Notice {
        team_id: site.team_id,
        event: EventType::EnvironmentFailed,
        also: None,
        message: Message {
            title: format!("Environment update failed for {}", site.name),
            text: reason.to_owned(),
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/sites/{}/environment", site.public_id))),
            facts: vec![Fact::new("Site", &site.domain)],
            picture: None,
        },
    }
}

/// The app may be without its database, which its health page does not always say.
pub fn database_password_stuck(site: &Site, reason: &str) -> Notice {
    Notice {
        team_id: site.team_id,
        event: EventType::EnvironmentFailed,
        also: None,
        message: Message {
            title: format!("The old database password of {} is not restored yet", site.name),
            text: reason.to_owned(),
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/sites/{}/database", site.public_id))),
            facts: vec![Fact::new("Site", &site.domain)],
            picture: None,
        },
    }
}

pub fn site_removal_failure(site: &Site, reason: &str) -> Notice {
    Notice {
        team_id: site.team_id,
        event: EventType::SiteRemovalFailed,
        also: None,
        message: Message {
            title: format!("Could not delete {}", site.name),
            text: reason.to_owned(),
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/sites/{}", site.public_id))),
            facts: vec![Fact::new("Site", &site.domain)],
            picture: None,
        },
    }
}

/// The check stays on: only the owner knows whether these are visitors.
pub(crate) fn check_refuses_much(site: &Site, alert: &ProtectionAlert) -> Notice {
    let domain = &site.domain;
    let (title, what, end) = match alert.check {
        Check::SignIn => (
            format!("The sign-in limit of {domain} refuses far more than usual"),
            "sign-in attempts",
            " The limit stays on.",
        ),
        Check::Uploads => (
            format!("Protection of {domain} refuses far more files than usual"),
            "files",
            "",
        ),
        _ => (
            format!("The limit of the whole site of {domain} refuses far more than usual"),
            "requests",
            " The limit stays on.",
        ),
    };
    let from = match alert.addresses {
        1 => "1 address".to_owned(),
        many => format!("{} addresses", thousands(many)),
    };
    let before = match alert.before_days {
        0 => String::new(),
        1 => format!(" In the day before, it was {}.", thousands(alert.before)),
        days => format!(" In the {days} days before, it was {}.", thousands(alert.before)),
    };
    let refused = thousands(alert.refused);
    let since = clock(alert.since);
    protection_notice(
        site,
        title,
        format!("Protection has refused {refused} {what} from {from} since {since}.{before}{end}"),
        Severity::Warning,
    )
}

/// It goes on counting and refuses nobody until somebody decides.
pub(crate) fn watch_over(site: &Site, requests: u64, files: u64, unknown: bool) -> Notice {
    let some = |count: u64, what: &str| match count {
        0 => None,
        1 => Some(format!("1 {what}")),
        many => Some(format!("{} {what}s", thousands(many))),
    };
    let found: Vec<String> = [some(requests, "request"), some(files, "file")]
        .into_iter()
        .flatten()
        .collect();
    let found = if found.is_empty() && unknown {
        "The server counted something that this version of Sokmo does not know.".to_owned()
    } else if found.is_empty() {
        "Protection would have refused nothing.".to_owned()
    } else {
        format!("Protection would have refused {}.", found.join(" and "))
    };
    protection_notice(
        site,
        format!("The watch period of {} is over", site.domain),
        format!("{found} Review the result, then turn Protection on."),
        Severity::Info,
    )
}

fn protection_notice(site: &Site, title: String, text: String, severity: Severity) -> Notice {
    Notice {
        team_id: site.team_id,
        event: EventType::SiteProtection,
        also: None,
        message: Message {
            title,
            text,
            severity,
            url: Some(panel_url(&format!("/sites/{}/protection", site.public_id))),
            facts: vec![Fact::new("Site", &site.domain)],
            picture: None,
        },
    }
}

/// Tells the team a server finished provisioning, or where it stopped.
pub async fn provision_finished(server: &Server, outcome: &ProvisionOutcome) {
    let name = &server.name;
    let (event, title, text, severity) = match outcome {
        ProvisionOutcome::Succeeded => (
            EventType::ProvisionSucceeded,
            format!("{name} is ready"),
            if server.role.can_create_site() {
                match Site::query().filter(Site::server_id.eq(server.id)).count().await {
                    Ok(0) => "You can add a site to it now.",
                    _ => "Its setup is complete.",
                }
            } else {
                "Its setup is complete."
            }
            .to_owned(),
            Severity::Success,
        ),
        ProvisionOutcome::Failed { position, step, reason } => (
            EventType::ProvisionFailed,
            format!("The setup of {name} failed"),
            format!(
                "Step {position} ({}) stopped: {}. Fix it, then press Retry on its page. The setup goes on at that step.",
                server
                    .role
                    .provisioning()
                    .steps(server.web_server.engine())
                    .into_iter()
                    .find(|(key, _)| key == step)
                    .map_or(*step, |(_, label)| label),
                truncate(reason.trim(), 300),
            ),
            Severity::Danger,
        ),
    };

    notify_quietly(Notice {
        team_id: server.team_id,
        event,
        also: None,
        message: Message {
            title,
            text,
            severity,
            url: Some(panel_url(&format!("/servers/{}", server.public_id))),
            facts: vec![
                Fact::data("Server", name.as_str()),
                Fact::new("IP", server.ip_address.to_string()),
            ],
            picture: None,
        },
    })
    .await;
}

/// How near a change must be for the alert to name it.
pub(super) const NEAR_MINUTES: i64 = 30;

/// The alert when a site has failed `failures` checks in a row. `status_code` is the last answer,
/// 0 when there was none.
///
/// With `way`, what keeps visitors from the server comes first. What changed on the site is no reason then.
pub fn site_down(
    site: &Site,
    failures: u32,
    status_code: i32,
    changed: Option<&WhatChanged>,
    way: Option<&Told>,
) -> Notice {
    if let Some(way) = way {
        return out_of_reach(site, failures, status_code, way);
    }
    let last = if status_code == 0 {
        "No answer".to_owned()
    } else {
        status_code.to_string()
    };
    let got = match status_code {
        0 => "The last check got no answer.".to_owned(),
        code => format!("The last answer was {code}."),
    };

    let mut facts = vec![
        Fact::new("Site", site.domain.as_str()),
        Fact::data("Last answer", last.as_str()),
    ];
    if let Some((changed, change)) = changed.and_then(|changed| Some((changed, changed.nearest(NEAR_MINUTES)?))) {
        let before = minutes(changed.since.duration_since(change.at).unsigned_abs());
        let by = change.by.as_ref().map(|by| format!("{by}, ")).unwrap_or_default();
        facts.push(Fact::new(
            "Recent change",
            format!("{} ({by}{before} before)", truncate(&change.what, 300)),
        ));
    }

    Notice {
        team_id: site.team_id,
        event: EventType::SiteDown,
        also: None,
        message: Message {
            title: format!("{} is down", site.name),
            text: format!(
                "The health check at {} {}. {got} Sokmo checks every minute and tells you when the site is back.",
                site.health_path,
                failed_times(failures)
            ),
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/sites/{}", site.public_id))),
            facts,
            picture: None,
        },
    }
}

fn failed_times(failures: u32) -> String {
    match failures {
        1 => "failed".to_owned(),
        _ => format!("failed {failures} times in a row"),
    }
}

fn out_of_reach(site: &Site, failures: u32, status_code: i32, way: &Told) -> Notice {
    // Only what this check got. The way was looked at after it.
    let last = match status_code {
        0 => "No answer".to_owned(),
        301 | 302 | 303 | 307 | 308 => format!("{status_code}, a redirect"),
        525 | 526 => format!("{status_code}, from Cloudflare"),
        code => code.to_string(),
    };
    let mut facts = vec![Fact::new("Site", site.domain.as_str())];
    if way.trouble == DomainTrouble::Circles {
        facts.push(Fact::new("Check at Cloudflare", "Encryption mode: \"Full (strict)\""));
    }
    facts.push(Fact::new("Last answer", last));
    Notice {
        team_id: site.team_id,
        event: EventType::SiteDown,
        also: None,
        message: Message {
            title: format!("{} is down", site.name),
            text: format!(
                "{} {} The health check at {} {}. Sokmo tells you when the site is back.",
                way.reason(false),
                way.repair,
                site.health_path,
                failed_times(failures)
            ),
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/sites/{}", site.public_id))),
            facts,
            picture: None,
        },
    }
}

/// What the checks saw of an outage that is over.
pub struct SeenOutage {
    /// From its first failed check, or the first after a time without checks, to the first good one that stayed.
    pub lasted: Option<Duration>,
    pub answers_since: Timestamp,
    /// The last failed check, when nobody checked for a while after it.
    pub seen_until: Option<Timestamp>,
    /// The site also failed before a time without checks.
    pub before: bool,
    /// How often it went away.
    pub times: i32,
}

/// The message when a site that was down answers `200` again and stayed well.
pub fn site_recovered(site: &Site, outage: &SeenOutage) -> Notice {
    let path = &site.health_path;
    let mut text = match (outage.seen_until, outage.lasted) {
        (Some(until), _) => format!(
            "The health check at {path} failed until {} and has passed since {}. Sokmo did not check all the time in between.",
            clock_or_day(until, outage.answers_since),
            clock(outage.answers_since)
        ),
        (None, Some(lasted)) => format!("The health check at {path} passes again after {}.", minutes(lasted)),
        (None, None) => format!("The health check at {path} passes again."),
    };
    if outage.before && outage.seen_until.is_none() {
        text.push_str(" The site was also down earlier, before a period without checks.");
    }
    text.push_str(&went_down(outage.times));

    Notice {
        team_id: site.team_id,
        event: EventType::SiteRecovered,
        also: None,
        message: Message {
            title: format!("{} is back up", site.name),
            text,
            severity: Severity::Success,
            url: Some(panel_url(&format!("/sites/{}", site.public_id))),
            facts: vec![Fact::new("Site", site.domain.as_str())],
            picture: None,
        },
    }
}

pub(crate) fn scheduler_status(site: &Site, stopped: bool, last_run_at: Option<Timestamp>) -> Notice {
    let (title, text, severity) = if stopped {
        let last = match last_run_at {
            Some(at) => format!("The last run was on {}.", at.strftime("%-d %b %Y, %H:%M UTC")),
            None => "Sokmo has not seen a run yet.".to_owned(),
        };
        (
            format!("Scheduler stopped on {}", site.name),
            format!("Scheduled tasks are not running. {last} The scheduler log can show why."),
            Severity::Warning,
        )
    } else {
        (
            format!("Scheduler is running again on {}", site.name),
            "Scheduled tasks are running again.".to_owned(),
            Severity::Success,
        )
    };

    Notice {
        team_id: site.team_id,
        event: EventType::SchedulerStopped,
        also: None,
        message: Message {
            title,
            text,
            severity,
            url: Some(panel_url(&format!("/sites/{}/logs?source=scheduler", site.public_id))),
            facts: vec![Fact::new("Site", site.domain.as_str())],
            picture: None,
        },
    }
}

/// The alert when Sokmo cannot reach a server. `down` holds the domains of its sites that fail too.
pub(crate) fn server_down(server: &Server, since: Timestamp, down: &[String]) -> Notice {
    let name = &server.name;
    let (reason, check) = connection_problem(server.metrics_error.as_deref().unwrap_or_default());
    let mut facts = vec![
        Fact::new("Server", name),
        Fact::new("IP", server.ip_address.to_string()),
    ];
    let mut text = format!(
        "Sokmo has had no SSH connection since {}: {reason}.",
        since.strftime("%-d %b %Y, %H:%M UTC")
    );
    if !down.is_empty() {
        let sites = some_of(down);
        facts.push(Fact::new("Sites down", sites));
    }
    text.push_str(&format!(" {}", check.replace("{port}", &server.ssh_port.to_string())));

    Notice {
        team_id: server.team_id,
        event: EventType::ServerDown,
        also: (!down.is_empty()).then_some(EventType::SiteDown),
        message: Message {
            title: format!("{name} is unreachable"),
            text,
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/servers/{}", server.public_id))),
            facts,
            picture: None,
        },
    }
}

/// The one alert for all sites that began to fail next to a change of their server, each with the time
/// of its first failed check.
pub(crate) fn sites_stopped(server: &Server, change: &ServerChange, down: &[(&Site, Timestamp)]) -> Notice {
    let since = down.iter().map(|(_, since)| *since).min().unwrap_or(change.happened_at);
    let domains: Vec<String> = down.iter().map(|(site, _)| site.domain.clone()).collect();
    let who = match down {
        [(site, _)] => site.name.clone(),
        many => format!("{} sites", many.len()),
    };
    let text = if change.restarted && since < change.happened_at {
        // The first failed check can come before the restart is known.
        let first = if down.len() > 1 { "The first of " } else { "" };
        format!(
            "{first}{who} stopped answering at {}, and {} restarted at {}.",
            clock(since),
            server.name,
            clock(change.happened_at)
        )
    } else if change.restarted {
        format!(
            "{who} stopped answering after {} restarted at {}.",
            server.name,
            clock(change.happened_at)
        )
    } else {
        format!(
            "{who} stopped answering at {}, right after {}.",
            clock(since),
            change
                .said_programs()
                .unwrap_or_else(|| "packages were updated".to_owned())
        )
    };
    let mut facts = vec![
        Fact::new("Server", &server.name),
        Fact::new(if down.len() == 1 { "Site" } else { "Sites" }, some_of(&domains)),
    ];
    facts.extend(about_change(change));

    Notice {
        team_id: server.team_id,
        event: EventType::SiteDown,
        also: None,
        message: Message {
            title: match down {
                [(site, _)] => format!("{} is down", site.name),
                many => format!("{} sites on {} are down", many.len(), server.name),
            },
            text: format!(
                "{text} Sokmo checks every minute and tells you when {} back.",
                if down.len() == 1 { "the site is" } else { "each site is" }
            ),
            severity: Severity::Danger,
            url: Some(panel_url(&match down {
                [(site, _)] => format!("/sites/{}", site.public_id),
                _ => format!("/servers/{}/updates", server.public_id),
            })),
            facts,
            picture: None,
        },
    }
}

/// The message when services did not come back while every site answers.
pub(crate) fn services_stopped(server: &Server, change: &ServerChange) -> Notice {
    let names: Vec<String> = change.services.0.iter().map(LostService::name).collect();
    let who = match names.as_slice() {
        [one] => server_changes::capital(one),
        many => format!("{} services", many.len()),
    };
    let after = match change.said_programs() {
        Some(programs) if !change.restarted => format!("{programs} at {}", clock(change.happened_at)),
        _ => format!("{} restarted at {}", server.name, clock(change.happened_at)),
    };
    let mut facts = vec![Fact::new("Server", &server.name)];
    facts.extend(about_change(change));

    Notice {
        team_id: server.team_id,
        event: EventType::ServiceStopped,
        also: Some(EventType::SiteDown),
        message: Message {
            title: format!("{who} did not start again on {}", server.name),
            text: format!("{who} did not start again after {after}."),
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/servers/{}/updates", server.public_id))),
            facts,
            picture: None,
        },
    }
}

/// The one alert for a database program that takes no connections. `change` is an update or a restart of
/// the server that it did not come back from.
pub(crate) fn database_down(
    server: &Server,
    monitor: &DatabaseMonitor,
    sites: &[Site],
    change: Option<&ServerChange>,
) -> Notice {
    let name = monitor.program().name();
    let since = clock(monitor.failing_since);
    let mut text = if monitor.runs() {
        format!("{name} is running but has not accepted connections since {since}.")
    } else {
        format!("{name} has not accepted connections since {since}.")
    };
    if let Some(change) = change {
        text.push_str(&match change.said_programs() {
            Some(programs) if !change.restarted => format!(" {programs} at {}.", clock(change.happened_at)),
            _ => format!(" {} restarted at {}.", server.name, clock(change.happened_at)),
        });
    }
    let domains: Vec<String> = sites.iter().map(|site| site.domain.clone()).collect();
    let down: Vec<String> = sites
        .iter()
        .filter(|site| site.status == SiteStatus::Down)
        .map(|site| site.domain.clone())
        .collect();
    text.push_str(match (sites.len(), down.len()) {
        (_, 0) => " Pages that need data fail, even on a site that passes its health check.",
        (all, down) if all == down => " Every site that uses it is down.",
        _ => " Pages that need data fail, even on sites that pass their health check.",
    });
    let verb = if monitor.runs() { "Restart" } else { "Start" };
    text.push_str(&format!(
        " {verb} it on the server's page. Sokmo tells you when it works again."
    ));
    let mut facts = vec![
        Fact::new("Server", &server.name),
        Fact::new(
            if domains.len() == 1 {
                "Site that uses it"
            } else {
                "Sites that use it"
            },
            some_of(&domains),
        ),
    ];
    if !down.is_empty() && down.len() < domains.len() {
        facts.push(Fact::new("Down now", some_of(&down)));
    }
    facts.extend(change.map(about_change).unwrap_or_default());

    Notice {
        team_id: server.team_id,
        event: EventType::DatabaseDown,
        also: Some(EventType::SiteDown),
        message: Message {
            title: if monitor.runs() {
                format!("{name} is not answering on {}", server.name)
            } else {
                format!("{name} is not running on {}", server.name)
            },
            text,
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/servers/{}", server.public_id))),
            facts,
            picture: None,
        },
    }
}

/// Without `outage` nobody knows how long that was.
pub(crate) fn database_recovered(
    server: &Server,
    monitor: &DatabaseMonitor,
    outage: Option<&Ended>,
    sites: &[Site],
) -> Notice {
    let name = monitor.program().name();
    let mut text = again(&format!("{name} accepts connections again"), outage);
    let mut facts = vec![Fact::new("Server", &server.name)];
    if !sites.is_empty() {
        text.push_str(" Sokmo goes on checking your live sites and alerts you if one stays down.");
        let domains: Vec<String> = sites.iter().map(|site| site.domain.clone()).collect();
        facts.push(Fact::new(
            if domains.len() == 1 {
                "Site that uses it"
            } else {
                "Sites that use it"
            },
            some_of(&domains),
        ));
    }

    Notice {
        team_id: server.team_id,
        event: EventType::DatabaseRecovered,
        also: Some(EventType::SiteRecovered),
        message: Message {
            title: format!("{name} is working again on {}", server.name),
            text,
            severity: Severity::Success,
            url: Some(panel_url(&format!("/servers/{}", server.public_id))),
            facts,
            picture: None,
        },
    }
}

fn about_change(change: &ServerChange) -> Vec<Fact> {
    let updated: Vec<String> = change
        .programs
        .0
        .iter()
        .map(|program| {
            let (from, to) = program.versions();
            format!("{} {from} → {to}", program.name())
        })
        .collect();
    // A message shows only the first ones, and nobody else tells about a database that it names.
    let database = |service: &&LostService| DatabaseKind::ALL.into_iter().any(|kind| service.is(kind));
    let (databases, others): (Vec<_>, Vec<_>) = change.services.0.iter().partition(database);
    let services: Vec<String> = databases.into_iter().chain(others).map(LostService::name).collect();
    [("Updated", updated), ("Did not start again", services)]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(label, names)| Fact::new(label, some_of(&names)))
        .collect()
}

fn clock(at: Timestamp) -> String {
    at.strftime("%H:%M UTC").to_string()
}

/// With the day, when it is not the day of `now`.
fn clock_or_day(at: Timestamp, now: Timestamp) -> String {
    let day = |at: Timestamp| at.strftime("%Y-%m-%d").to_string();
    if day(at) == day(now) {
        clock(at)
    } else {
        at.strftime("%-d %b %Y, %H:%M UTC").to_string()
    }
}

fn again(what: &str, outage: Option<&Ended>) -> String {
    outage.map_or_else(
        || format!("{what}."),
        |ended| format!("{what} after {}.{}", ended.length(), went_down(ended.outage.times)),
    )
}

/// Nothing for an outage without a good check in between.
fn went_down(times: i32) -> String {
    if times > 1 {
        format!(" It went down {times} times.")
    } else {
        String::new()
    }
}

/// The message when Sokmo reaches a server again. `with_sites` says the alert spoke for its sites too.
pub(crate) fn server_recovered(server: &Server, outage: Option<&Ended>, with_sites: bool) -> Notice {
    let mut text = again("The SSH connection works again", outage);
    if with_sites {
        text.push_str(" Sokmo goes on checking your live sites and alerts you if one stays down.");
    }

    Notice {
        team_id: server.team_id,
        event: EventType::ServerRecovered,
        also: with_sites.then_some(EventType::SiteRecovered),
        message: Message {
            title: format!("{} is reachable again", server.name),
            text,
            severity: Severity::Success,
            url: Some(panel_url(&format!("/servers/{}", server.public_id))),
            facts: vec![Fact::new("Server", &server.name)],
            picture: None,
        },
    }
}

/// What an SSH error means and what to check first. The raw error stays in the panel.
fn connection_problem(error: &str) -> (&'static str, &'static str) {
    let error = error.to_ascii_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| error.contains(part));
    if has(&["host key", "host identification"]) {
        (
            "the server's SSH host key is not the one Sokmo trusts",
            "Check whether the server was rebuilt, then compare the fingerprint on its page.",
        )
    } else if has(&["permission denied", "too many authentication failures"]) {
        (
            "the server refused Sokmo's key",
            "Check that Sokmo's key and user still exist on the server.",
        )
    } else if has(&["connection refused"]) {
        (
            "the server refused the connection",
            "Check that SSH is running on port {port} and that the firewall allows the panel.",
        )
    } else if has(&["timed out", "timeout", "no route", "unreachable"]) {
        (
            "the server did not answer",
            "Check with your provider that the server is running, then check that its firewall allows the panel on port {port}.",
        )
    } else {
        (
            "the connection failed",
            "Check with your provider that the server is running. The server's page shows the error.",
        )
    }
}

fn some_of(names: &[String]) -> String {
    const SHOWN: usize = 5;
    let shown = names[..names.len().min(SHOWN)].join(", ");
    match names.len().saturating_sub(SHOWN) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// A site in a message about backups.
pub(crate) struct FailedBackups {
    pub site: Uuid,
    pub name: String,
    pub domain: String,
    pub reason: Option<String>,
    /// In a message about restore tests, when the backup that was tested is from.
    pub last_good_at: Option<Timestamp>,
}

pub(crate) fn backups_failed(team_id: u64, sites: &[FailedBackups]) -> Notice {
    let (title, text) = match sites {
        [site] => (
            format!("Backup of {} failed", site.name),
            format!(
                "It failed twice. {} Sokmo tries again at the next scheduled time.",
                site.reason.as_deref().unwrap_or("The Backups page shows why.")
            ),
        ),
        _ => (
            format!("Backups of {} sites failed", sites.len()),
            "They failed twice. Sokmo tries again at the next scheduled time. The Backups page shows why.".to_owned(),
        ),
    };
    about_backups(
        team_id,
        EventType::BackupFailed,
        None,
        sites,
        title,
        text,
        Severity::Danger,
    )
}

pub(crate) fn backups_missing(team_id: u64, sites: &[FailedBackups]) -> Notice {
    let (title, text) = match sites {
        [site] => (
            format!("No recent backup of {}", site.name),
            match site.last_good_at {
                Some(at) => format!("The last good backup is from {}.", at.strftime("%-d %b %Y, %H:%M UTC")),
                None => "No backup has succeeded since backups were turned on.".to_owned(),
            },
        ),
        _ => (
            format!("No recent backup of {} sites", sites.len()),
            "Their last good backup is more than 2 days old, or they have none.".to_owned(),
        ),
    };
    about_backups(
        team_id,
        EventType::BackupMissing,
        None,
        sites,
        title,
        text,
        Severity::Danger,
    )
}

/// The end of either problem. `failed` says that the team heard "Backup failed" about these sites.
pub(crate) fn backups_recovered(team_id: u64, sites: &[FailedBackups], failed: bool) -> Notice {
    let title = match sites {
        [site] => format!("Backups of {} are working again", site.name),
        _ => format!("Backups of {} sites are working again", sites.len()),
    };
    let (event, also) = if failed {
        (EventType::BackupFailed, Some(EventType::BackupMissing))
    } else {
        (EventType::BackupMissing, None)
    };
    let text = "A new backup succeeded.".to_owned();
    about_backups(team_id, event, also, sites, title, text, Severity::Success)
}

pub(crate) fn panel_copy_failed(team_id: u64, reason: Option<&str>) -> Notice {
    let reason = reason.unwrap_or("The Backups page shows why.");
    about_panel_copy(
        team_id,
        EventType::BackupFailed,
        None,
        "Copy of Sokmo failed",
        format!("It failed twice. {reason} Sokmo tries again the next night."),
        Severity::Danger,
    )
}

pub(crate) fn panel_copy_missing(team_id: u64, last_good_at: Option<Timestamp>) -> Notice {
    let text = match last_good_at {
        Some(at) => format!("The last good copy is from {}.", at.strftime("%-d %b %Y, %H:%M UTC")),
        None => "No copy has succeeded since the nightly copy was turned on.".to_owned(),
    };
    about_panel_copy(
        team_id,
        EventType::BackupMissing,
        None,
        "No recent copy of Sokmo",
        text,
        Severity::Danger,
    )
}

/// The end of either problem. `failed` says that the team heard "Copy of Sokmo failed".
pub(crate) fn panel_copy_works(team_id: u64, failed: bool) -> Notice {
    let (event, also) = if failed {
        (EventType::BackupFailed, Some(EventType::BackupMissing))
    } else {
        (EventType::BackupMissing, None)
    };
    about_panel_copy(
        team_id,
        event,
        also,
        "Copies of Sokmo are working again",
        "A new copy succeeded.".to_owned(),
        Severity::Success,
    )
}

fn about_panel_copy(
    team_id: u64,
    event: EventType,
    also: Option<EventType>,
    title: &str,
    text: String,
    severity: Severity,
) -> Notice {
    Notice {
        team_id,
        event,
        also,
        message: Message {
            title: title.to_owned(),
            text,
            severity,
            url: Some(panel_url("/backups")),
            facts: vec![Fact::new("Copy of", "Sokmo itself")],
            picture: None,
        },
    }
}

pub(crate) fn restore_tests_failed(team_id: u64, sites: &[FailedBackups]) -> Notice {
    let (title, text) = match sites {
        [site] => {
            let from = match site.last_good_at {
                Some(at) => format!("The backup from {}", at.strftime("%-d %b %Y, %H:%M UTC")),
                None => "The newest backup".to_owned(),
            };
            (
                format!("Restore test of {} failed", site.name),
                format!(
                    "{from} could not be restored. {} The live site was not changed. Sokmo tests again the next night.",
                    site.reason.as_deref().unwrap_or("The site's Backups tab shows why.")
                ),
            )
        }
        _ => (
            format!("Restore tests of {} sites failed", sites.len()),
            "Their newest backups could not be restored. The live sites were not changed. The Backups page shows why."
                .to_owned(),
        ),
    };
    about_backups(
        team_id,
        EventType::RestoreTestFailed,
        None,
        sites,
        title,
        text,
        Severity::Danger,
    )
}

pub(crate) fn restore_tests_passed(team_id: u64, sites: &[FailedBackups]) -> Notice {
    let title = match sites {
        [site] => format!("Backups of {} can be restored again", site.name),
        _ => format!("Backups of {} sites can be restored again", sites.len()),
    };
    let text = "The newest backup was restored with all its tables.".to_owned();
    about_backups(
        team_id,
        EventType::RestoreTestFailed,
        None,
        sites,
        title,
        text,
        Severity::Success,
    )
}

fn about_backups(
    team_id: u64,
    event: EventType,
    also: Option<EventType>,
    sites: &[FailedBackups],
    title: String,
    text: String,
    severity: Severity,
) -> Notice {
    let (label, path) = match sites {
        [site] => ("Site", format!("/sites/{}/backups", site.site)),
        _ => ("Sites", "/backups".to_owned()),
    };
    let domains: Vec<String> = sites.iter().map(|site| site.domain.clone()).collect();
    Notice {
        team_id,
        event,
        also,
        message: Message {
            title,
            text,
            severity,
            url: Some(panel_url(&path)),
            facts: vec![Fact::new(label, some_of(&domains))],
            picture: None,
        },
    }
}

/// How many problems a message names, so that the command and the link always fit.
const PROBLEMS_IN_MESSAGE: usize = 3;

/// `new` are the fixes that the owners did not hear about yet, newest first, and `told` counts the others that
/// the panel lacks. `closed_by` has them all.
pub(crate) fn panel_security(team_id: u64, closed_by: &str, new: &[&SecurityFix], told: usize) -> Notice {
    let (closes, these) = match new.len() {
        1 => ("a security problem".to_owned(), "this problem"),
        count => (format!("{count} security problems"), "these problems"),
    };
    let mut about: Vec<String> = new
        .iter()
        .take(PROBLEMS_IN_MESSAGE)
        .map(|fix| fix.about.clone())
        .collect();
    if new.len() > PROBLEMS_IN_MESSAGE {
        about.push(format!("And {} more.", new.len() - PROBLEMS_IN_MESSAGE));
    }
    let others = match told {
        0 => String::new(),
        count => format!(", and {count} that you were told about before"),
    };
    Notice {
        team_id,
        event: EventType::PanelSecurity,
        also: None,
        message: Message {
            title: format!("Update Sokmo: {closed_by} fixes {closes}"),
            text: format!(
                "{} Your panel has {these}{others}. Press Update now in the panel, or run the command on its server. Your sites keep running during the update.",
                about.join(" "),
            ),
            severity: Severity::Danger,
            url: Some(panel_url("/settings/about")),
            facts: vec![
                Fact::new("Your version", panel_updates::running_version()),
                Fact::new("Command", "curl -fsSL https://sokmo.io/install.sh | sudo bash"),
            ],
            picture: None,
        },
    }
}

pub(crate) fn metric_notice(
    server: &Server,
    event: EventType,
    used: u8,
    limit: u8,
    disk: Option<(&str, i64)>,
) -> Notice {
    let recovered = matches!(
        event,
        EventType::CpuRecovered | EventType::MemoryRecovered | EventType::DiskRecovered
    );
    let name = &server.name;
    let mut facts = vec![
        Fact::data("Server", name),
        Fact::data("Now", format!("{used}%")),
        Fact::data("Limit", format!("{limit}%")),
    ];
    let (mut text, next) = if let Some((mount, free)) = disk {
        let gb = free as f64 / 1_000_000_000.0;
        facts.push(Fact::data("Free", format!("{gb:.1} GB")));
        (
            format!(
                "Disk {mount} is {used}% full, with {gb:.1} GB free. Sokmo alerts at {limit}% or when less than 2 GB is free."
            ),
            "Look for large logs and old releases.",
        )
    } else if matches!(event, EventType::CpuHigh | EventType::CpuRecovered) {
        (
            format!("CPU load is {used}%. Sokmo alerts at {limit}%."),
            "Check which processes are busy.",
        )
    } else {
        (
            format!("Memory use is {used}%. Sokmo alerts at {limit}%."),
            "Check which processes use the most memory.",
        )
    };
    if !recovered {
        text = format!("{text} {next}");
    }

    Notice {
        team_id: server.team_id,
        event,
        also: None,
        message: Message {
            title: format!("{} on {name}", event.label()),
            text,
            severity: if recovered {
                Severity::Success
            } else {
                Severity::Warning
            },
            url: Some(panel_url(&format!("/servers/{}", server.public_id))),
            facts,
            picture: None,
        },
    }
}

/// The message the Notifications page's "Send test" button sends.
pub fn test_message(channel_name: &str) -> Message {
    Message {
        title: "Test message from Sokmo".to_owned(),
        text: format!("The channel \"{channel_name}\" works. Alerts from Sokmo arrive here."),
        severity: Severity::Info,
        url: Some(panel_url("/notifications")),
        facts: Vec::new(),
        picture: None,
    }
}

pub(super) fn minutes(duration: Duration) -> String {
    match duration.as_secs() / 60 {
        0 | 1 => "about a minute".to_owned(),
        minutes if minutes < 120 => format!("{minutes} minutes"),
        minutes => {
            let hours = minutes / 60;
            match minutes % 60 {
                0 => format!("{hours} hours"),
                1 => format!("{hours} hours 1 minute"),
                rest => format!("{hours} hours {rest} minutes"),
            }
        }
    }
}
