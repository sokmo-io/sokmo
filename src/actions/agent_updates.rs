//! Keeping every server's sokmo-agent at the version this panel needs.
//!
//! unattended-upgrades installs new agent packages within a day. When the panel needs a newer
//! one sooner (it starts using a new operation), it reads each agent server's version every five
//! minutes with the metrics, and updates the server itself when it is older than
//! [`agent::REQUIRED_AGENT`]. A failed update is retried at most once an hour.

use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::json;
use sokmo_engine::agent;

use crate::models::{ActorType, AuditLog, Server};
use crate::services::commands::capture;
use crate::services::remote::Connection;

/// How long after a failed update the panel tries again.
const RETRY_AFTER_MINUTES: i64 = 60;

fn label(version: (u64, u64, u64)) -> String {
    format!("{}.{}.{}", version.0, version.1, version.2)
}

/// What the server's agent reports about itself.
#[derive(Clone, Copy)]
struct Reported {
    version: (u64, u64, u64),
    /// Whether `configure` finished for this version (its postinst, or a later run).
    configured: bool,
}

async fn read(connection: &Connection) -> laravel::Result<Option<Reported>> {
    let output = capture(&*connection.runner, &agent::version()).await?;
    if !output.succeeded {
        return Ok(None);
    }
    let text = output.lines.join("\n");
    Ok(agent::parse_version(&text).map(|version| Reported {
        version,
        configured: agent::is_configured(&text),
    }))
}

/// The last line a failed command printed, for the error shown on the server page.
fn last_words(lines: &[String]) -> String {
    lines
        .iter()
        .rev()
        .find(|line| !line.trim().is_empty())
        .cloned()
        .unwrap_or_default()
}

/// Reads the server's agent version and updates the agent when it is older than the panel
/// needs, or applies its settings again (`configure`) when its package's postinst did not finish.
/// Returns the version the server runs afterwards. Servers still on root are left alone.
pub async fn keep_current(connection: &Connection, server: &mut Server) -> laravel::Result<Option<(u64, u64, u64)>> {
    if server.ssh_user != agent::USER {
        return Ok(None);
    }
    let Some(mut helper) = read(connection).await? else {
        update!(server {
            agent_update_error: Some("The server did not report its sokmo-agent version.")
        })
        .await?;
        return Ok(None);
    };
    let due = server
        .agent_update_tried_at
        .is_none_or(|at| at.plus(RETRY_AFTER_MINUTES.minutes()).is_past());
    let mut failure: Option<String> = None;
    let mut updated_now = false;

    if helper.version < agent::REQUIRED_AGENT && due {
        update!(server {
            agent_update_tried_at: Some(laravel::now())
        })
        .await?;
        let from = helper.version;
        let ran = capture(&*connection.runner, &agent::update()).await?;
        if let Some(after) = read(connection).await? {
            helper = after;
        }
        let current = helper.version >= agent::REQUIRED_AGENT;
        updated_now = current;
        if !current {
            failure = Some(last_words(&ran.lines));
        }
        record(
            server,
            "agent.update",
            current,
            json!({ "from": label(from), "to": label(helper.version), "reason": failure }),
        )
        .await?;
    }
    // Right after an update, or once an hour.
    if helper.version >= agent::REQUIRED_AGENT && !helper.configured && (due || updated_now) {
        update!(server {
            agent_update_tried_at: Some(laravel::now())
        })
        .await?;
        let ran = capture(&*connection.runner, &agent::configure()).await?;
        if let Some(after) = read(connection).await? {
            helper = after;
        }
        if !helper.configured {
            failure = Some(last_words(&ran.lines));
        }
        record(
            server,
            "agent.configure",
            helper.configured,
            json!({ "version": label(helper.version), "reason": failure }),
        )
        .await?;
    }

    let error = if helper.version < agent::REQUIRED_AGENT {
        Some(format!(
            "sokmo-agent {} is older than the {} this panel needs. {}",
            label(helper.version),
            label(agent::REQUIRED_AGENT),
            match &failure {
                Some(reason) => format!("Updating it failed: {reason}"),
                None => "Sokmo updates it automatically and retries every hour.".to_owned(),
            }
        ))
    } else if !helper.configured {
        Some(format!(
            "sokmo-agent {} is installed but its server settings (sshd rule, sudoers) are not applied. {}",
            label(helper.version),
            match &failure {
                Some(reason) => format!("Applying them failed: {reason}"),
                None => "Sokmo retries every hour.".to_owned(),
            }
        ))
    } else {
        None
    };
    // Between hourly attempts, keep the reason the last one failed rather than a generic line,
    // as long as it is about the same problem (both start with the same sentence).
    let same_problem = |old: &str, new: &str| old.split(". ").next() == new.split(". ").next();
    let error = match (&error, &failure, &server.agent_update_error) {
        (Some(new), None, Some(old)) if same_problem(old, new) => Some(old.clone()),
        _ => error,
    };
    if server.agent_version.as_deref() != Some(label(helper.version).as_str()) || server.agent_update_error != error {
        update!(server {
            agent_version: Some(label(helper.version)),
            agent_update_error: error,
        })
        .await?;
    }
    Ok(Some(helper.version))
}

async fn record(server: &Server, action: &str, succeeded: bool, meta: serde_json::Value) -> laravel::Result<()> {
    create!(AuditLog {
        team_id: server.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action,
        target: &server.name,
        result: if succeeded { "succeeded" } else { "failed" },
        meta: Some(meta),
    })
    .await?;
    Ok(())
}
