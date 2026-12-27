//! The notices for each event, in plain words. Reasons quoted from logs pass through the site's
//! [`Redactor`] first, so a `.env` value never reaches a channel.

use std::time::Duration;

use laravel::str::Uuid;
use laravel::time::Timestamp;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::protection::Check;
use sokmo_engine::{DomainTrouble, ProvisionOutcome};

use crate::actions::build_frontends::FRONTEND_STEPS;
use crate::actions::deployments::{AFTER_LIVE, BEFORE_LIVE, DEPLOY_STEPS, ROLLBACK_STEPS, TRY_NEW};
use crate::actions::domain_way::Told;
use crate::actions::panel_updates;
use crate::actions::server_builds::BUILD_STEPS;
use crate::actions::server_changes;
use crate::actions::site_protection::thousands;
use crate::actions::what_changed::WhatChanged;
use crate::models::{
    DatabaseMonitor, Deployment, DeploymentStatus, LostService, PROVISION_STEPS, ProtectionAlert, Release, Server,
    ServerChange, Site, SiteStatus, Trigger,
};
use crate::notifications::{
    Ended, EventType, Fact, Message, Notice, Severity, notify, notify_quietly, panel_url, truncate,
};
use crate::services::release_signature::SecurityFix;
use crate::support::redact::Redactor;

pub fn environment_failure(site: &Site, reason: &str) -> Notice {
    Notice {
        team_id: site.team_id,
        event: EventType::EnvironmentFailed,
        also: None,
        message: Message {
            title: format!("Could not apply the environment for {}", site.name),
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
            title: format!("The database password of {} is not back yet", site.name),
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
            "tries",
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
        1 => format!(" In the day before it was {}.", thousands(alert.before)),
        days => format!(" In the {days} days before it was {}.", thousands(alert.before)),
    };
    let refused = thousands(alert.refused);
    let since = clock(alert.since);
    protection_notice(
        site,
        title,
        format!("{refused} {what} since {since}, from {from}.{before}{end}"),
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
        "The server counted something that Sokmo did not know.".to_owned()
    } else if found.is_empty() {
        "It would have refused nobody.".to_owned()
    } else {
        format!("It would have refused {}.", found.join(" and "))
    };
    protection_notice(
        site,
        format!("Watch of {} is over", site.domain),
        format!("{found} Look at them and turn Protection on."),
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

pub async fn deploy_start_failed(site: &Site, sha: &str, reason: &str) {
    notify_quietly(Notice {
        team_id: site.team_id,
        event: EventType::DeployFailed,
        also: None,
        message: Message {
            title: format!("Could not deploy {sha} to {}", site.name),
            text: reason.to_owned(),
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/sites/{}", site.public_id))),
            facts: vec![Fact::new("Site", &site.domain), Fact::new("Release", sha)],
            picture: None,
        },
    })
    .await;
}

/// Tells the team how a deploy or rollback ended. `site` is the site as the run left it, unless a newer
/// deploy has run since: then the message says nothing about how the site stands.
pub async fn deploy_finished(
    deployment: &Deployment,
    site: &Site,
    release: &Release,
    is_rollback: bool,
    failed_step: Option<&str>,
    reason: Option<&str>,
) -> laravel::Result<()> {
    let name = &site.name;
    let sha = release.short_sha();
    let by = started_by(deployment);
    let health = &site.health_path;
    let step = failed_step.map(step_label).unwrap_or_else(|| "a step".to_owned());
    let reason = reason
        .map(|reason| truncate(Redactor::for_deploy(site, deployment).redact(reason).trim(), 300))
        .unwrap_or_else(|| "no reason was given".to_owned());
    let site_up = site.status == SiteStatus::Up;
    // A switch can work although its answer never came.
    let went_live = site.current_release_id == Some(deployment.release_id)
        && deployment.previous_release_id != Some(deployment.release_id);
    let overtaken = Deployment::query()
        .filter(Deployment::site_id.eq(site.id) & Deployment::id.gt(deployment.id))
        .filter(Deployment::started_at.is_not_null())
        .order_by(Deployment::id)
        .value(Deployment::id)
        .await?
        .is_some();

    // What kept visitors away then says nothing about now.
    let over = deployment.out_of_reach() && (overtaken || site_up || deployment.reached_at.is_some());

    let (event, title, mut text, severity) = match (deployment.status, is_rollback) {
        (DeploymentStatus::Succeeded, false) => (
            EventType::DeploySucceeded,
            format!("Deployed {sha} to {name}"),
            format!("{health} answered 200. {by}."),
            Severity::Success,
        ),
        (DeploymentStatus::Succeeded, true) => (
            EventType::DeployRolledBack,
            format!("{name} is back on {sha}"),
            format!("The rollback finished and {health} answers 200. {by}."),
            Severity::Info,
        ),
        (_, _) if deployment.restored_healthy == Some(false) => (
            if is_rollback {
                EventType::DeployFailed
            } else {
                EventType::DeployRolledBack
            },
            format!("Rolled back {name}"),
            format!("Rolled back, but the previous release is failing too: the server may be the problem. {by}."),
            Severity::Danger,
        ),
        (DeploymentStatus::Failed, true) if deployment.restored_healthy == Some(true) => (
            EventType::DeployFailed,
            format!("{name} is back on {sha}"),
            format!("The previous release is healthy again, but {step} failed: {reason}. {by}."),
            Severity::Warning,
        ),
        // A release that did not pass its trial was never live.
        (DeploymentStatus::Failed, false)
            if deployment.cause.as_deref() == Some("server") && failed_step != Some(TRY_NEW.0) =>
        {
            (
                EventType::DeployFailed,
                format!("Deploy of {sha} to {name} failed"),
                format!("Not rolled back: the server has a problem. {by}."),
                Severity::Warning,
            )
        }
        (DeploymentStatus::Failed, _) if over => (
            EventType::DeployFailed,
            format!("Visitors did not reach {name}"),
            format!("{sha} worked on its server, so Sokmo kept it live. {by}."),
            Severity::Warning,
        ),
        (DeploymentStatus::Failed, _) if deployment.out_of_reach() => (
            EventType::DeployFailed,
            format!("Visitors do not reach {name}"),
            format!("{sha} is live and works on its server, so Sokmo kept it live. {by}."),
            Severity::Danger,
        ),
        (DeploymentStatus::RolledBack, _) => (
            EventType::DeployRolledBack,
            format!("Rolled back {name}"),
            format!("{sha} failed at {step}. The previous release is back, and it answers {health} again. {by}."),
            Severity::Warning,
        ),
        (_, rollback) => (
            EventType::DeployFailed,
            if rollback {
                format!("Rolling {name} back to {sha} failed")
            } else {
                format!("Deploy of {sha} to {name} failed")
            },
            if overtaken {
                format!("It stopped at {step}: {reason}. {by}.")
            } else if site.release_unknown() {
                format!(
                    "It stopped at {step}: {reason}. The live release is unknown. Check current on the server. {by}."
                )
            } else if site_up && site.running_release.is_some() {
                format!(
                    "It stopped at {step}: {reason}. The site answers, but a part of the app still runs another release than the live one. Restart it on the page of the site. {by}."
                )
            } else if site_up && went_live {
                format!("It stopped at {step}: {reason}. {sha} is live all the same, and {health} answers 200. {by}.")
            } else if site_up {
                format!("It stopped at {step}: {reason}. The release that was live still is. {by}.")
            } else {
                format!("It stopped at {step}: {reason}. The site isn't answering {health}. {by}.")
            },
            Severity::Danger,
        ),
    };

    if overtaken {
        text.push_str(" A newer deploy has run since.");
    } else if over && site_up {
        text.push_str(" The site answers now.");
    }
    if let Some(findings) = deployment.findings.as_ref().filter(|_| !over) {
        for finding in findings.iter() {
            text.push_str(&format!(" {}. {}", finding.message, finding.action));
        }
    }
    let mut facts = vec![Fact::new("Site", site.domain.as_str()), Fact::new("Release", sha)];
    if let Some(step) = failed_step {
        facts.push(Fact::new("Step", step_label(step)));
    }

    notify(Notice {
        team_id: deployment.team_id,
        event,
        also: (deployment.trigger == Trigger::Mcp).then_some(EventType::AgentDeploy),
        message: Message {
            title,
            text,
            severity,
            url: Some(panel_url(&format!("/deployments/{}", deployment.public_id))),
            facts,
            picture: None,
        },
    })
    .await?;
    Ok(())
}

/// Tells the team a server finished provisioning, or where it stopped.
pub async fn provision_finished(server: &Server, outcome: &ProvisionOutcome) {
    let name = &server.name;
    let facts = vec![
        Fact::new("Server", name.as_str()),
        Fact::new("IP", server.ip_address.to_string()),
    ];

    let (event, title, text, severity) = match outcome {
        ProvisionOutcome::Succeeded => (
            EventType::ProvisionSucceeded,
            format!("{name} is ready"),
            if server.role.can_create_site() {
                format!(
                    "Finished provisioning {name} ({}). Sites waiting for it are being set up now.",
                    server.ip_address
                )
            } else {
                format!("Finished provisioning {name} ({}).", server.ip_address)
            },
            Severity::Success,
        ),
        ProvisionOutcome::Failed { position, step, reason } => (
            EventType::ProvisionFailed,
            format!("Provisioning {name} failed"),
            format!(
                "Step {position} ({}) stopped: {}. Fix it and press Provision again; it picks up at that step.",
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
            facts,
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
        "no answer at all".to_owned()
    } else {
        format!("answered {status_code}")
    };

    let mut facts = vec![
        Fact::new("Site", site.domain.as_str()),
        Fact::new("Last answer", last.as_str()),
    ];
    if let Some((changed, change)) = changed.and_then(|changed| Some((changed, changed.nearest(NEAR_MINUTES)?))) {
        let before = minutes(changed.since.duration_since(change.at).unsigned_abs());
        let by = change.by.as_ref().map(|by| format!(" by {by}")).unwrap_or_default();
        facts.push(Fact::new(
            "Changed before",
            format!("{}{by}, {before} before", change.what),
        ));
    }

    Notice {
        team_id: site.team_id,
        event: EventType::SiteDown,
        also: None,
        message: Message {
            title: format!("{} is down", site.name),
            text: format!(
                "GET {} failed {failures} checks in a row; the last one got {last}. Checks continue every minute; you'll hear when it's back.",
                site.health_path
            ),
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/sites/{}", site.public_id))),
            facts,
            picture: None,
        },
    }
}

fn out_of_reach(site: &Site, failures: u32, status_code: i32, way: &Told) -> Notice {
    // Only what this check got. The way was looked at after it.
    let last = match status_code {
        0 => "no answer at all".to_owned(),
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
                "{} {} GET {} failed {failures} checks in a row. You'll hear when it's back.",
                way.reason(false),
                way.repair,
                site.health_path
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
            "{path} failed until {} and answers 200 again since {}, with a time without checks in between.",
            clock_or_day(until, outage.answers_since),
            clock(outage.answers_since)
        ),
        (None, Some(lasted)) => format!("{path} answers 200 again after {}.", minutes(lasted)),
        (None, None) => format!("{path} answers 200 again."),
    };
    if outage.before && outage.seen_until.is_none() {
        text.push_str(" It was down before that too, with a time without checks in between.");
    }
    text.push_str(&went_away(outage.times));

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
            Some(at) => format!("The scheduler last ran at {}.", at.strftime("%H:%M UTC on %Y-%m-%d")),
            None => "Sokmo has never seen the scheduler run.".to_owned(),
        };
        (
            format!("Scheduler stopped on {}", site.name),
            format!("Scheduled tasks are not running. {last} Check the scheduler log."),
            Severity::Warning,
        )
    } else {
        (
            format!("Scheduler running again on {}", site.name),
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
        "Sokmo has not reached it over SSH since {}: {reason}.",
        since.strftime("%H:%M UTC on %Y-%m-%d")
    );
    if !down.is_empty() {
        let sites = some_of(down);
        text.push_str(&format!(" Down with it: {sites}."));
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
    let text = if change.restarted {
        let verb = if down.len() == 1 { "does" } else { "do" };
        format!(
            "{who} {verb} not answer since {} was started again at {}.",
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
            text: format!("{text} Checks continue every minute; you'll hear when each one is back."),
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
        _ => format!("{} was started again at {}", server.name, clock(change.happened_at)),
    };
    let mut facts = vec![Fact::new("Server", &server.name)];
    facts.extend(about_change(change));

    Notice {
        team_id: server.team_id,
        event: EventType::ServiceStopped,
        also: Some(EventType::SiteDown),
        message: Message {
            title: format!("{who} did not come back on {}", server.name),
            text: format!("{who} did not come back after {after}."),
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
        format!("{name} runs, but it has taken no connections since {since}.")
    } else {
        format!("It has taken no connections since {since}.")
    };
    if let Some(change) = change {
        text.push_str(&match change.said_programs() {
            Some(programs) if !change.restarted => format!(" {programs} at {}.", clock(change.happened_at)),
            _ => format!(" {} was started again at {}.", server.name, clock(change.happened_at)),
        });
    }
    let domains: Vec<String> = sites.iter().map(|site| site.domain.clone()).collect();
    let down: Vec<String> = sites
        .iter()
        .filter(|site| site.status == SiteStatus::Down)
        .map(|site| site.domain.clone())
        .collect();
    text.push_str(match (sites.len(), down.len()) {
        (_, 0) => " Pages that need data fail, also on a site that still answers its check.",
        (all, down) if all == down => " Every site that uses it is down.",
        _ => " Pages that need data fail, also on the sites that still answer their check.",
    });
    let verb = if monitor.runs() { "Restart" } else { "Start" };
    text.push_str(&format!(" {verb} it on the server's page; you'll hear when it's back."));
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
                format!("{name} does not answer on {}", server.name)
            } else {
                format!("{name} does not run on {}", server.name)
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
    let mut text = again("It takes connections again", outage);
    let mut facts = vec![Fact::new("Server", &server.name)];
    if !sites.is_empty() {
        text.push_str(" A site that stays down gets its own alert in a few minutes.");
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
            title: format!("{name} works again on {}", server.name),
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
    [("Updated", updated), ("Did not come back", services)]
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
        format!("{} on {}", clock(at), day(at))
    }
}

fn again(what: &str, outage: Option<&Ended>) -> String {
    outage.map_or_else(
        || format!("{what}."),
        |ended| format!("{what} after {}.{}", ended.length(), went_away(ended.outage.times)),
    )
}

/// Nothing for an outage without a good check in between.
fn went_away(times: i32) -> String {
    if times > 1 {
        format!(" It went away {times} times.")
    } else {
        String::new()
    }
}

/// The message when Sokmo reaches a server again. `with_sites` says the alert spoke for its sites too.
pub(crate) fn server_recovered(server: &Server, outage: Option<&Ended>, with_sites: bool) -> Notice {
    let mut text = again("SSH works again", outage);
    if with_sites {
        text.push_str(" A site that stays down gets its own alert in a few minutes.");
    }

    Notice {
        team_id: server.team_id,
        event: EventType::ServerRecovered,
        also: with_sites.then_some(EventType::SiteRecovered),
        message: Message {
            title: format!("{} answers again", server.name),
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
            "its SSH host key is not the one Sokmo trusts",
            "Check whether the server was rebuilt, then compare the fingerprint on its page.",
        )
    } else if has(&["permission denied", "too many authentication failures"]) {
        (
            "it refused Sokmo's key",
            "Check that nobody removed Sokmo's key or its user on the server.",
        )
    } else if has(&["connection refused"]) {
        (
            "it refused the connection",
            "Check that SSH is running on port {port} and that the firewall lets the panel in.",
        )
    } else if has(&["timed out", "timeout", "no route", "unreachable"]) {
        (
            "it did not answer",
            "Check at its provider that it is running, then that its firewall lets the panel in on port {port}.",
        )
    } else {
        (
            "the SSH connection failed",
            "Check at its provider that it is running. The server page shows the error.",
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
                "It failed twice. {} Sokmo tries again at the next planned time.",
                site.reason.as_deref().unwrap_or("The Backups page says why.")
            ),
        ),
        _ => (
            format!("Backups of {} sites failed", sites.len()),
            "They failed twice. Sokmo tries again at the next planned time. The Backups page says why.".to_owned(),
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
            format!("No good backup of {}", site.name),
            match site.last_good_at {
                Some(at) => format!("The last good one is from {}.", at.strftime("%Y-%m-%d %H:%M UTC")),
                None => "There has been none since backups were turned on.".to_owned(),
            },
        ),
        _ => (
            format!("No good backup of {} sites", sites.len()),
            "Their last good backup is older than 2 days, or there is none.".to_owned(),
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
        [site] => format!("Backups of {} work again", site.name),
        _ => format!("Backups of {} sites work again", sites.len()),
    };
    let (event, also) = if failed {
        (EventType::BackupFailed, Some(EventType::BackupMissing))
    } else {
        (EventType::BackupMissing, None)
    };
    let text = "There is a new good backup.".to_owned();
    about_backups(team_id, event, also, sites, title, text, Severity::Success)
}

pub(crate) fn panel_copy_failed(team_id: u64, reason: Option<&str>) -> Notice {
    let reason = reason.unwrap_or("The Backups page says why.");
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
        Some(at) => format!("The last good one is from {}.", at.strftime("%Y-%m-%d %H:%M UTC")),
        None => "There has been none since the nightly copy was turned on.".to_owned(),
    };
    about_panel_copy(
        team_id,
        EventType::BackupMissing,
        None,
        "No good copy of Sokmo",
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
        "Copies of Sokmo work again",
        "There is a new good copy.".to_owned(),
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
                Some(at) => format!("The backup from {}", at.strftime("%Y-%m-%d %H:%M UTC")),
                None => "The newest backup".to_owned(),
            };
            (
                format!("Restore test of {} failed", site.name),
                format!(
                    "{from} does not restore. {} The site itself is not changed. Sokmo tests again the next night.",
                    site.reason.as_deref().unwrap_or("The site's Backups tab says why.")
                ),
            )
        }
        _ => (
            format!("Restore tests of {} sites failed", sites.len()),
            "Their newest backups do not restore. The sites themselves are not changed. The Backups page says why."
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
        [site] => format!("Backups of {} restore again", site.name),
        _ => format!("Backups of {} sites restore again", sites.len()),
    };
    let text = "The newest backup was restored with every table.".to_owned();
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
        count => format!(", and {count} that you heard about before"),
    };
    Notice {
        team_id,
        event: EventType::PanelSecurity,
        also: None,
        message: Message {
            title: format!("Update Sokmo: {closed_by} closes {closes}"),
            text: format!(
                "{} Your panel has {these}{others}. Press Update now in the panel, or run the command on its server. Your apps keep running.",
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
        Fact::new("Server", name),
        Fact::new("Now", format!("{used}%")),
        Fact::new("Limit", format!("{limit}%")),
    ];
    let (mut text, next) = if let Some((mount, free)) = disk {
        let gb = free as f64 / 1_000_000_000.0;
        facts.push(Fact::new("Free", format!("{gb:.1} GB")));
        (
            format!(
                "Disk {mount} on {name} is {used}% full, with {gb:.1} GB left. It alerts at {limit}% or below 2 GB free."
            ),
            "Check logs and old releases.",
        )
    } else if matches!(event, EventType::CpuHigh | EventType::CpuRecovered) {
        (
            format!("CPU load on {name} is {used}% (limit {limit}%)."),
            "Check busy processes and disk waits.",
        )
    } else {
        (
            format!("Memory use on {name} is {used}% (limit {limit}%)."),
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
        title: "Test notification from Sokmo".to_owned(),
        text: format!(
            "This is a test from Sokmo for the channel \"{channel_name}\". If you can read it, alerts will reach you here."
        ),
        severity: Severity::Info,
        url: Some(panel_url("/notifications")),
        facts: Vec::new(),
        picture: None,
    }
}

fn started_by(deployment: &Deployment) -> String {
    match deployment.trigger {
        Trigger::Push => format!("Started by a push from {}", deployment.actor),
        Trigger::Manual => format!("Started by {} in the panel", deployment.actor),
        Trigger::Mcp => format!("Started by the AI client {} through MCP", deployment.actor),
    }
}

/// A provisioning, deploy or rollback step's label.
fn step_label(key: &str) -> String {
    PROVISION_STEPS
        .iter()
        .chain(DEPLOY_STEPS.iter())
        .chain(ROLLBACK_STEPS.iter())
        .chain(BUILD_STEPS.iter())
        .chain(FRONTEND_STEPS.iter())
        .chain([&TRY_NEW, &BEFORE_LIVE, &AFTER_LIVE])
        .find(|(step, _)| *step == key)
        .map(|(_, label)| (*label).to_owned())
        .unwrap_or_else(|| key.replace(['_', '-'], " "))
}

pub(super) fn minutes(duration: Duration) -> String {
    match duration.as_secs() / 60 {
        0 | 1 => "about a minute".to_owned(),
        minutes if minutes < 120 => format!("{minutes} minutes"),
        minutes => {
            let rest = minutes % 60;
            let unit = if rest == 1 { "minute" } else { "minutes" };
            format!("{} hours {rest} {unit}", minutes / 60)
        }
    }
}
