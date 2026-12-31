//! What the team hears when a deploy ends.

use sokmo_engine::Finding;
use sokmo_engine::deploy::RESTORED_FAILED;

use crate::actions::build_frontends::FRONTEND_STEPS;
use crate::actions::deployments::{AFTER_LIVE, BEFORE_LIVE, DEPLOY_STEPS, ROLLBACK_STEPS, TRY_NEW};
use crate::actions::server_builds::BUILD_STEPS;
use crate::models::{Deployment, DeploymentStatus, PROVISION_STEPS, Release, Site, SiteStatus, Trigger, oldest_of};
use crate::notifications::{EventType, Fact, Message, Notice, Severity, notify, notify_quietly, panel_url, truncate};
use crate::support::redact::Redactor;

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
    failed_after_live_step: Option<i16>,
) -> laravel::Result<()> {
    let overtaken = oldest_of(Deployment::query(), Deployment::site_id, site.id)
        .filter(Deployment::id.gt(deployment.id) & Deployment::started_at.is_not_null())
        .value(Deployment::id)
        .await?
        .is_some();

    let site_up = site.status == SiteStatus::Up;
    // What kept visitors away then says nothing about now.
    let over = out_of_reach_is_past(deployment, overtaken, site_up);

    let findings = deployment
        .findings
        .as_deref()
        .filter(|_| !over)
        .map_or(&[][..], Vec::as_slice);
    let details = Details::new(reason, findings, || Redactor::for_deploy(site, deployment));
    let (event, title, mut text, severity) = outcome(
        deployment,
        site,
        release.short_sha(),
        is_rollback,
        failed_step,
        &details,
        overtaken,
    );
    if overtaken {
        text.push_str(" A newer deploy has run since.");
    } else if over && site_up {
        text.push_str(" The site is answering now.");
    }
    let mut path = format!("/deployments/{}", deployment.public_id);
    if let Some(position) = failed_after_live_step {
        text.push_str(" The command that runs after going live failed. The deploy log shows why.");
        path.push_str(&format!("#step-{position}"));
    }
    details.append_findings(&mut text);
    let mut facts = vec![
        Fact::new("Site", site.domain.as_str()),
        Fact::new("Release", release.short_sha()),
    ];
    if let Some(step) = failed_step.or(failed_after_live_step.map(|_| AFTER_LIVE.0)) {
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
            url: Some(panel_url(&path)),
            facts,
            picture: None,
        },
    })
    .await?;
    Ok(())
}

fn out_of_reach_is_past(deployment: &Deployment, overtaken: bool, site_up: bool) -> bool {
    deployment.out_of_reach() && (overtaken || site_up || deployment.reached_at.is_some())
}

fn outcome(
    deployment: &Deployment,
    site: &Site,
    sha: &str,
    is_rollback: bool,
    failed_step: Option<&str>,
    details: &Details<'_>,
    overtaken: bool,
) -> (EventType, String, String, Severity) {
    let name = &site.name;
    let by = started_by(deployment);
    let health = &site.health_path;
    // A deploy that was lost before it began has no step.
    let step = failed_step.map(step_label);
    let stopped = match &step {
        Some(step) => format!("he step \"{step}\" failed"),
        None if is_rollback => "he rollback stopped".to_owned(),
        None => "he deploy stopped".to_owned(),
    };
    let reason = details
        .reason
        .as_deref()
        .map(|reason| truncate(reason.trim(), 300))
        .unwrap_or_else(|| "no reason was given".to_owned());
    match (deployment.status, is_rollback) {
        (DeploymentStatus::Succeeded, false) => (
            EventType::DeploySucceeded,
            format!("Deployed {sha} to {name}"),
            format!("The health check at {health} passed. {by}."),
            Severity::Success,
        ),
        (DeploymentStatus::Succeeded, true) => (
            EventType::DeployRolledBack,
            format!("{name} is back on {sha}"),
            format!("The rollback finished and the health check at {health} passed. {by}."),
            Severity::Info,
        ),
        (_, _) if deployment.restored_healthy == Some(false) => (
            if is_rollback {
                EventType::DeployFailed
            } else {
                EventType::DeployRolledBack
            },
            format!("Rolled back {name}"),
            details.failed_check(&by),
            Severity::Danger,
        ),
        (DeploymentStatus::Failed, true) if deployment.restored_healthy == Some(true) => (
            EventType::DeployFailed,
            format!("{name} is back on {sha}"),
            format!("The previous release is live again, but t{stopped}: {reason}. {by}."),
            Severity::Warning,
        ),
        (DeploymentStatus::Failed, false) if kept_for_server(deployment, failed_step) => (
            EventType::DeployFailed,
            format!("Deploy of {sha} to {name} failed"),
            details.server_problem(&by),
            Severity::Warning,
        ),
        (DeploymentStatus::Failed, _) if out_of_reach_is_past(deployment, overtaken, site.status == SiteStatus::Up) => {
            (
                EventType::DeployFailed,
                format!("Visitors could not reach {name}"),
                format!("Release {sha} worked on the server itself, so Sokmo kept it live. {by}."),
                Severity::Warning,
            )
        }
        (DeploymentStatus::Failed, _) if deployment.out_of_reach() => (
            EventType::DeployFailed,
            format!("Visitors cannot reach {name}"),
            format!("Release {sha} works on the server itself, so Sokmo kept it live. {by}."),
            Severity::Danger,
        ),
        (DeploymentStatus::RolledBack, _) => (
            EventType::DeployRolledBack,
            format!("Rolled back {name}"),
            details.rolled_back(sha, step.as_deref(), health, &by),
            Severity::Warning,
        ),
        (_, rollback) => (
            EventType::DeployFailed,
            if rollback {
                format!("Rollback of {name} to {sha} failed")
            } else {
                format!("Deploy of {sha} to {name} failed")
            },
            stopped_text(
                deployment,
                site,
                sha,
                &details.stopped(&stopped, &reason, failed_step),
                &by,
                overtaken,
            ),
            Severity::Danger,
        ),
    }
}

fn stopped_text(deployment: &Deployment, site: &Site, sha: &str, stopped: &str, by: &str, overtaken: bool) -> String {
    if overtaken {
        return format!("{stopped} {by}.");
    }
    let health = &site.health_path;
    let site_up = site.status == SiteStatus::Up;
    // A switch can work although its answer never came.
    let went_live = site.current_release_id == Some(deployment.release_id)
        && deployment.previous_release_id != Some(deployment.release_id);
    if site.release_unknown() {
        format!("{stopped} Sokmo could not tell which release is live. Check the site on its server. {by}.")
    } else if site_up && site.running_release.is_some() {
        format!(
            "{stopped} The site answers, but part of the app still runs a different release. Restart the app on the site's page. {by}."
        )
    } else if site_up && went_live {
        format!("{stopped} Release {sha} is live anyway, and the health check at {health} passes. {by}.")
    } else if site_up {
        format!("{stopped} The release that was live before is still live. {by}.")
    } else if site.status == SiteStatus::Unknown {
        format!("{stopped} The status of the site is unknown. Open the site to see if it works. {by}.")
    } else {
        format!("{stopped} The site does not pass its health check at {health}. {by}.")
    }
}

fn started_by(deployment: &Deployment) -> String {
    match deployment.trigger {
        Trigger::Push => format!("Started by a push from {}", deployment.actor),
        Trigger::Manual => format!("Started by {} in the panel", deployment.actor),
        Trigger::Mcp => format!("Started by the AI client {} through MCP", deployment.actor),
        Trigger::Unknown => format!("Started by {}", deployment.actor),
    }
}

/// Whether the new release stayed live because of a problem of its server. One that stopped before the switch or
/// did not pass its trial was never live.
fn kept_for_server(deployment: &Deployment, failed_step: Option<&str>) -> bool {
    deployment.cause.as_deref() == Some("server")
        && !failed_step.is_some_and(|step| step == TRY_NEW.0 || prepares(step))
}

/// Whether this step of a deploy comes before anything of the new release runs for visitors.
fn prepares(key: &str) -> bool {
    DEPLOY_STEPS
        .iter()
        .take_while(|(step, _)| *step != "switch")
        .chain([&BEFORE_LIVE])
        .any(|(step, _)| *step == key)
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

struct Details<'a> {
    reason: Option<String>,
    findings: &'a [Finding],
}

impl<'a> Details<'a> {
    fn new(reason: Option<&str>, findings: &'a [Finding], redactor: impl FnOnce() -> Redactor) -> Self {
        Self {
            reason: reason.map(|reason| redactor().redact(reason)),
            findings,
        }
    }

    fn failed_check(&self, by: &str) -> String {
        let reason = self.extra_reason(RESTORED_FAILED);
        format!("{RESTORED_FAILED}.{reason} The deploy log shows more. {by}.")
    }

    fn server_problem(&self, by: &str) -> String {
        let summary = "Not rolled back: the server has a problem";
        let reason = self.extra_reason(summary);
        format!("{summary}.{reason} {by}.")
    }

    fn rolled_back(&self, sha: &str, step: Option<&str>, health: &str, by: &str) -> String {
        let reason = self.extra_reason("");
        let at = step.map(|step| format!(" at the step \"{step}\"")).unwrap_or_default();
        format!(
            "Release {sha} failed{at}.{reason} The previous release is live again and passes the health check at {health}. {by}."
        )
    }

    /// A finding ends the message of a deploy that switched nothing, so the reason does not say it too.
    fn stopped(&self, stopped: &str, reason: &str, failed_step: Option<&str>) -> String {
        if failed_step.is_some_and(prepares) && !self.findings.is_empty() {
            format!("T{stopped}.{}", self.extra_reason(""))
        } else {
            format!("T{stopped}: {reason}.")
        }
    }

    // The engine puts its summary and findings before a server error, and findings after a rollback error.
    fn extra_reason(&self, summary: &str) -> String {
        let mut told = self.reason.clone().unwrap_or_default();
        for Finding { message, action } in self.findings {
            told = told.replace(&format!("{message}. {action}"), "");
        }
        let mut reason = told.trim().trim_end_matches('.');
        reason = without_prefix(reason, summary);
        for finding in self.findings {
            reason = without_prefix(reason, &finding.message);
        }
        for finding in self.findings.iter().rev() {
            let message = finding.message.trim().trim_end_matches('.');
            if reason == message {
                return String::new();
            }
            if let Some(rest) = reason.strip_suffix(message).and_then(|rest| rest.strip_suffix(". ")) {
                reason = rest;
            }
        }
        let reason = truncate(reason.trim(), 300);
        if reason.is_empty() {
            String::new()
        } else if reason.ends_with(['.', '?', '!', '…']) {
            format!(" {reason}")
        } else {
            format!(" {reason}.")
        }
    }

    fn append_findings(&self, text: &mut String) {
        for finding in self.findings {
            text.push_str(&format!(" {}. {}", finding.message, finding.action));
        }
    }
}

fn without_prefix<'a>(reason: &'a str, prefix: &str) -> &'a str {
    let prefix = prefix.trim().trim_end_matches('.');
    match reason.strip_prefix(prefix) {
        Some("") => "",
        Some(rest) => rest.strip_prefix(". ").unwrap_or(reason),
        None => reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BY: &str = "Started by a push";

    fn rollback(reason: Option<&str>, findings: &[Finding]) -> String {
        let details = Details {
            reason: reason.map(str::to_owned),
            findings,
        };
        let mut text = details.rolled_back("a82fe10", Some("Health check"), "/up", BY);
        details.append_findings(&mut text);
        text
    }

    #[test]
    fn a_rollback_gives_the_reason_and_the_result() {
        let text = rollback(Some(" /up answered 503. "), &[]);
        assert!(text.contains("/up answered 503."), "{text}");
        assert!(text.contains("The previous release is live again and passes the health check at /up."));
        assert!(!text.contains(".."));
    }

    #[test]
    fn a_secret_in_a_rollback_reason_is_hidden_before_the_cut() {
        let secret = "example-value";
        let reason = format!("{}{}{}", "x".repeat(289), secret, "x".repeat(300));
        let details = Details::new(Some(&reason), &[], || {
            Redactor::for_environment(&format!("APP_KEY={secret}"))
        });
        let text = details.rolled_back("a82fe10", Some("Health check"), "/up", BY);
        assert!(text.contains("[redacted]…"), "{text}");
        assert!(!text.contains("example"));
    }

    #[test]
    fn a_rollback_without_a_reason_keeps_the_step_and_the_result() {
        for reason in [None, Some("  ")] {
            assert_eq!(
                rollback(reason, &[]),
                "Release a82fe10 failed at the step \"Health check\". The previous release is live again and passes the health check at /up. Started by a push."
            );
        }
    }

    fn finding() -> Finding {
        Finding {
            message: "The disk is full".into(),
            action: "Free space.".into(),
        }
    }

    #[test]
    fn the_finding_and_its_action_appear_once_without_losing_a_different_reason() {
        for reason in ["The disk is full.", "/up answered 500. The disk is full"] {
            let text = rollback(Some(reason), &[finding()]);
            assert_eq!(text.matches("The disk is full").count(), 1, "{text}");
            assert_eq!(text.matches("Free space.").count(), 1);
            assert_eq!(text.contains("/up answered 500"), reason.starts_with("/up"), "{text}");
        }
    }

    #[test]
    fn a_server_problem_keeps_the_error_beside_the_diagnosis() {
        let details = Details {
            reason: Some("Not rolled back: the server has a problem. The disk is full. Restart exited with 1".into()),
            findings: &[finding()],
        };
        let mut text = details.server_problem(BY);
        details.append_findings(&mut text);
        assert!(text.contains("Restart exited with 1"), "{text}");
        assert_eq!(text.matches("Not rolled back").count(), 1);
        assert_eq!(text.matches("The disk is full").count(), 1);
        assert!(text.contains("Free space."));
    }

    #[test]
    fn a_reason_that_is_the_finding_leaves_only_what_else_happened() {
        let finding = Finding {
            message: "The disk of the server is full".into(),
            action: "Free some space, then deploy again.".into(),
        };
        let findings = [finding];
        for (before, after, left) in [
            ("", "", ""),
            (
                "",
                " Its migrations have already run",
                " Its migrations have already run.",
            ),
            ("The cache failed. ", "", " The cache failed."),
        ] {
            let reason = format!("{before}The disk of the server is full. Free some space, then deploy again.{after}");
            let details = Details {
                reason: Some(reason),
                findings: &findings,
            };
            assert_eq!(details.extra_reason(""), left);
        }
    }

    #[test]
    fn a_failed_restored_check_does_not_diagnose_the_server() {
        let details = Details {
            reason: Some(format!(
                "{RESTORED_FAILED}. Timed out. Original failure: Restart failed"
            )),
            findings: &[],
        };
        let text = details.failed_check(BY);
        assert_eq!(text.matches(RESTORED_FAILED).count(), 1, "{text}");
        assert!(text.contains("Restart failed"));
        assert!(!text.contains("server"), "{text}");
    }
}
