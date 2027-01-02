//! Keeping every server's sokmo-agent at the version this panel needs.
//!
//! unattended-upgrades installs new agent packages within a day. When the panel needs a newer
//! one sooner (it starts using a new operation), it reads each agent server's version every five
//! minutes with the metrics, and updates the server itself when it is older than
//! the minimum for its role. A failed update is retried at most once an hour.

use std::net::IpAddr;

use laravel::cache::{self, LockTimeout};
use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::json;
use sokmo_engine::agent;
use sokmo_engine::arrival::ARRIVAL_AGENT;
use sokmo_engine::build::BUILD_AGENT;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::protection::PROTECTION_AGENT;
use sokmo_engine::redis::REDIS_AGENT;

use super::agent_alerts;
use crate::actions::site_protection::needs_agent;
use crate::models::{ActorType, AuditLog, Runtime, Server, ServerDatabase, Site};
use crate::services::commands::{Captured, capture, capture_data};
use crate::services::remote::Connection;
use crate::support::writes::once;

/// How long after a failed update the panel tries again.
const RETRY_AFTER_MINUTES: i64 = 60;

/// The same after a change of SSH keys. Somebody may have lost access, but the change can concern
/// many sites of one server, and each has a job with three tries.
const RETRY_FOR_KEYS_MINUTES: i64 = 2;

/// In the error of an installation that Ubuntu did not finish, and in no other one.
const UNFINISHED: &str = "is installed, but Ubuntu did not finish its installation.";

fn label(version: (u64, u64, u64)) -> String {
    format!("{}.{}.{}", version.0, version.1, version.2)
}

/// What the server's agent reports about itself.
#[derive(Clone)]
struct Reported {
    version: (u64, u64, u64),
    protocol: Option<i32>,
    /// Whether security setup finished for this version (its postinst, or a later run).
    configured: bool,
    tuning_errors: Option<usize>,
    /// Ubuntu did not finish the installation of the package. Only agents since 0.15.0 say it.
    unfinished: Option<bool>,
    /// The agent asked Ubuntu and got no answer.
    unfinished_unknown: bool,
    reboot_window: Option<bool>,
    postgres_restart_pending: Option<bool>,
    /// Of the program beside PostgreSQL.
    database_restart_pending: Option<bool>,
    /// The server does not know any more which list of Cloudflare's networks it has.
    cloudflare_list_lost: bool,
    /// Where a program does not listen although sites need it. An older agent says nothing of it.
    database_unreachable: Vec<(DatabaseKind, IpAddr)>,
}

impl Reported {
    fn works(&self, required: (u64, u64, u64)) -> bool {
        self.version >= required && self.configured && self.unfinished != Some(true)
    }
}

async fn read(connection: &Connection, server: &mut Server) -> laravel::Result<Option<Reported>> {
    let result = capture_data(&*connection.runner, &agent::version()).await.map(report);
    if matches!(result, Ok(Some(_))) {
        agent_alerts::answered(server).await;
    } else if let Err(error) = Box::pin(agent_alerts::missed(server)).await {
        tracing::warn!(server_id = server.id, %error, "could not record a missed agent check");
    }
    result
}

fn report(output: Captured) -> Option<Reported> {
    let text = output.lines.join("\n");
    let version = agent::parse_version(&text).filter(|_| output.succeeded)?;
    let flag = |key: &str| text.lines().find_map(|line| line.strip_prefix(key)?.parse().ok());
    Some(Reported {
        version,
        protocol: agent::parse_protocol(&text).map(|protocol| protocol.try_into().unwrap_or(i32::MAX)),
        configured: agent::is_configured(&text),
        tuning_errors: text
            .lines()
            .find_map(|line| line.strip_prefix("tuning_errors=")?.parse().ok()),
        unfinished: flag("package_unfinished="),
        unfinished_unknown: text.lines().any(|line| line == "package_unfinished=unknown"),
        reboot_window: flag("reboot_window="),
        postgres_restart_pending: flag("postgres_restart_pending="),
        database_restart_pending: flag("database_restart_pending="),
        cloudflare_list_lost: flag("cloudflare_list_lost=") == Some(true),
        database_unreachable: text
            .lines()
            .filter_map(|line| {
                let (kind, address) = line.strip_prefix("database_unreachable=")?.split_once(' ')?;
                Some((DatabaseKind::from_key(kind)?, address.parse().ok()?))
            })
            .collect(),
    })
}

/// Every report goes through here before the next command: an agent with a newer protocol gets none.
async fn heard(connection: &Connection, server: &mut Server, found: &Reported) -> laravel::Result<()> {
    if server.agent_protocol != found.protocol {
        update!(server {
            agent_protocol: found.protocol
        })
        .await?;
    }
    let newer = server.newer_agent();
    connection.agent_too_new(newer.is_some());
    let version = Some(label(found.version));
    if newer.is_some() && (server.agent_update_error != newer || server.agent_version != version) {
        update!(server {
            agent_version: version,
            agent_update_error: newer,
        })
        .await?;
    }
    Ok(())
}

async fn ask(connection: &Connection, server: &mut Server) -> laravel::Result<Option<Reported>> {
    let found = read(connection, server).await?;
    if let Some(found) = &found {
        heard(connection, server, found).await?;
    }
    Ok(found)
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

/// [`keep_current`] for an action a person just asked for: update now instead of waiting for the
/// hourly retry, so a grant or a setup does not fail because an earlier try came too soon.
pub async fn keep_current_now(
    connection: &Connection,
    server: &mut Server,
    minimum: (u64, u64, u64),
) -> laravel::Result<Option<(u64, u64, u64)>> {
    reconcile(connection, server, minimum, None).await
}

/// [`keep_current`] for something that waits until the agent is at least this one.
pub async fn keep_current_for(
    connection: &Connection,
    server: &mut Server,
    minimum: (u64, u64, u64),
) -> laravel::Result<Option<(u64, u64, u64)>> {
    reconcile(connection, server, minimum, Some(RETRY_AFTER_MINUTES)).await
}

/// A move prevents an upgrade, but an unrelated feature must not hold up a revocation.
pub(super) async fn keys_during_move(
    connection: &Connection,
    server: &mut Server,
    minimum: (u64, u64, u64),
) -> laravel::Result<Option<(u64, u64, u64)>> {
    let Some(reason) = super::site_move::server_reason(server.id).await? else {
        return Ok(None);
    };
    let helper = look(connection, server).await?;
    let Some(helper) = helper.filter(|agent| server.newer_agent().is_none() && agent.works(minimum)) else {
        return Err(laravel::Error::msg(reason));
    };
    let required = server.required_agent().await?;
    save(connection, server, required, helper, None).await
}

/// [`keep_current`] for a change of SSH keys.
pub async fn keep_current_for_keys(
    connection: &Connection,
    server: &mut Server,
    minimum: (u64, u64, u64),
) -> laravel::Result<Option<(u64, u64, u64)>> {
    reconcile(connection, server, minimum, Some(RETRY_FOR_KEYS_MINUTES)).await
}

/// Call this before anything of a site goes to its server. Agents before 0.13.0 cannot set up
/// or deploy Laravel PHP, and cannot redirect other domains. Other sites need nothing here, and no
/// command runs for them, unless the panel did not understand the agent the last time.
pub async fn ready_for(connection: &Connection, server: &mut Server, site: &Site) -> Result<(), String> {
    let Some((what, minimum)) = needs(connection, site) else {
        return match server.newer_agent() {
            None => Ok(()),
            Some(_) => Box::pin(understood(connection, server)).await,
        };
    };
    let version = Box::pin(keep_current_now(connection, server, minimum)).await;
    if matches!(version, Ok(Some(version)) if version >= minimum) {
        return Ok(());
    }
    Err(server.newer_agent().unwrap_or_else(|| {
        format!(
            "{what} need sokmo-agent {} or later. Check the server page and retry.",
            label(minimum)
        )
    }))
}

/// [`ready_for`] for a deploy. It changes the most, so it does not go by what the agent said minutes ago.
pub async fn ready_to_deploy(connection: &Connection, server: &mut Server, site: &Site) -> Result<(), String> {
    match needs(connection, site) {
        None => Box::pin(understood(connection, server)).await,
        Some(_) => ready_for(connection, server, site).await,
    }
}

/// Which sites need a certain agent, and which one.
fn needs(connection: &Connection, site: &Site) -> Option<(String, (u64, u64, u64))> {
    site_requirement(connection.target.web_server, connection.agent(), site)
}

pub(super) fn site_requirement(
    web_server: sokmo_engine::WebServer,
    on_agent: bool,
    site: &Site,
) -> Option<(String, (u64, u64, u64))> {
    // A server still on root renders the files with the panel's own templates.
    // The newest of them stands first: a site gets only one.
    Some(if site.horizon {
        ("Sites with Laravel Horizon".into(), REDIS_AGENT)
    } else if let Some(version) = agent::agent_for_queues(&site.queues).filter(|_| on_agent) {
        (
            format!("Queue names over {} characters", agent::SHORT_QUEUE_NAME),
            version,
        )
    } else if !site.arrival.is_direct() {
        ("Sites behind a proxy".into(), ARRIVAL_AGENT)
    } else if site.arrival_reset {
        ("Sites that were behind a proxy".into(), ARRIVAL_AGENT)
    } else if needs_agent(site) {
        ("Protected sites".into(), PROTECTION_AGENT)
    } else if !web_server.is_default() {
        (format!("Servers with {}", web_server.name()), agent::WEB_SERVER_AGENT)
    } else if !site.redirects.is_empty() && on_agent {
        ("Domains that redirect".into(), agent::REDIRECTS_AGENT)
    } else if site.runtime == Runtime::Php {
        ("Laravel PHP sites".into(), agent::PHP_AGENT)
    } else {
        return None;
    })
}

/// Somebody else can have installed or updated the agent since the panel last looked. Without an answer the
/// panel keeps what it knew: only its own database makes this an error.
pub async fn note_version(connection: &Connection, server: &mut Server) -> laravel::Result<()> {
    if !connection.agent() {
        return Ok(());
    }
    let found = read(connection, server).await.unwrap_or_else(|error| {
        tracing::warn!(server_id = server.id, %error, "could not read the version of the agent");
        None
    });
    let Some(found) = found else {
        return Ok(());
    };
    if server.agent_version.as_deref() != Some(label(found.version).as_str()) {
        update!(server {
            agent_version: Some(label(found.version))
        })
        .await?;
    }
    heard(connection, server, &found).await
}

/// Asks the server whether this panel understands its agent.
async fn understood(connection: &Connection, server: &mut Server) -> Result<(), String> {
    if let Err(error) = note_version(connection, server).await {
        tracing::warn!(server_id = server.id, %error, "could not save the version of the agent");
    }
    server.newer_agent().map_or(Ok(()), Err)
}

/// An older agent migrates the live release of a PHP site with the settings that visitors still use.
pub async fn ready_to_migrate_live(connection: &Connection, server: &mut Server) -> Result<(), String> {
    let minimum = agent::MIGRATE_LIVE_AGENT;
    let version = Box::pin(keep_current_now(connection, server, minimum)).await;
    if matches!(version, Ok(Some(version)) if version >= minimum) {
        return Ok(());
    }
    Err(server.newer_agent().unwrap_or_else(|| {
        format!(
            "This build is live already, and the settings changed since. Its migrations would still use the old ones: \
             that needs sokmo-agent {} or later. Update the agent on the server page, or deploy a new build.",
            label(minimum)
        )
    }))
}

/// The commands of a site run after its migrations, so an agent that cannot run them must not begin.
pub async fn ready_for_commands(connection: &Connection, server: &mut Server) -> Result<(), String> {
    let version = Box::pin(keep_current_now(connection, server, BUILD_AGENT)).await;
    if matches!(version, Ok(Some(version)) if version >= BUILD_AGENT) {
        return Ok(());
    }
    Err(server.newer_agent().unwrap_or_else(|| {
        format!(
            "The commands of this site before and after going live need sokmo-agent {} or later. Update the agent on \
             the server page, or remove the commands in the build settings of the site.",
            label(BUILD_AGENT)
        )
    }))
}

/// Reads the server's agent version and updates the agent when it is older than the panel
/// needs or its installation did not finish, or retries `configure` after a security failure or tuning warning.
/// Returns the version the server runs afterwards, or `None` when it did not say it or [`Server::newer_agent`] says
/// why it does not matter. Servers still on root are left alone.
pub async fn keep_current(connection: &Connection, server: &mut Server) -> laravel::Result<Option<(u64, u64, u64)>> {
    reconcile(connection, server, agent::REQUIRED_AGENT, Some(RETRY_AFTER_MINUTES)).await
}

/// What the agent says now, or `None` when the server gave no answer about it.
async fn look(connection: &Connection, server: &mut Server) -> laravel::Result<Option<Reported>> {
    // It stays true until the server says otherwise.
    let was_unfinished = server
        .agent_update_error
        .as_deref()
        .is_some_and(|error| error.contains(UNFINISHED));
    let Some(mut helper) = ask(connection, server).await? else {
        if !was_unfinished {
            update!(server {
                agent_update_error: Some("The server did not report its sokmo-agent version.")
            })
            .await?;
        }
        return Ok(None);
    };
    if helper.unfinished_unknown {
        helper.unfinished = Some(was_unfinished);
    }
    Ok(Some(helper))
}

pub(super) fn update_lock(id: u64) -> laravel::Result<cache::Lock> {
    cache::lock(&format!("server:{id}:agent-update"), 15.minutes())
}

/// Without `wait` a person asked, and an earlier try does not hold them back.
async fn reconcile(
    connection: &Connection,
    server: &mut Server,
    minimum: (u64, u64, u64),
    wait: Option<i64>,
) -> laravel::Result<Option<(u64, u64, u64)>> {
    if server.ssh_user != agent::USER {
        return Ok(None);
    }
    let Some(helper) = look(connection, server).await? else {
        return Ok(None);
    };
    if server.newer_agent().is_some() {
        return Ok(None);
    }
    let required = server.required_agent().await?.max(minimum);
    let works = helper.works(required);
    if works && helper.tuning_errors.unwrap_or_default() == 0 {
        return save(connection, server, required, helper, None).await;
    }

    // One job at a time. Without an answer the server may still be at it, so the lock then ends by itself.
    let lock = update_lock(server.id)?;
    let patience = if wait.is_some() { 5.seconds() } else { 5.minutes() };
    let mine = match lock.block(patience).await {
        Ok(()) => true,
        Err(error) if !error.is::<LockTimeout>() => return Err(error),
        // What only runs slower holds nobody up.
        Err(_) if works => return Ok(Some(helper.version)),
        Err(_) if wait.is_some() => {
            return Err(laravel::Error::msg(
                "Sokmo updates the sokmo-agent of this server right now, and goes on with this after it.",
            ));
        }
        // It can be the lock of an update that lost its connection. If not, Ubuntu lets one installation
        // wait for the other.
        Err(_) => false,
    };
    let mut open = false;
    let version = repair(connection, server, required, wait, helper, &mut open).await;
    if mine
        && !open
        && let Err(error) = lock.release().await
    {
        tracing::warn!(server_id = server.id, %error, "could not give back the turn to update sokmo-agent");
    }
    version
}

/// Updates or configures the agent when it is time for a try, and saves what the server says then.
/// `open` stays true when a command ended without an answer.
async fn repair(
    connection: &Connection,
    server: &mut Server,
    required: (u64, u64, u64),
    wait: Option<i64>,
    mut helper: Reported,
    open: &mut bool,
) -> laravel::Result<Option<(u64, u64, u64)>> {
    if let Some(reason) = super::site_move::server_reason(server.id).await? {
        if helper.works(required) {
            return save(connection, server, required, helper, None).await;
        }
        return Err(laravel::Error::msg(reason));
    }
    // Another job can have done it since the server answered.
    let now = Server::find_or_fail(server.id).await?;
    let same = now.agent_update_tried_at == server.agent_update_tried_at
        && now.agent_version == server.agent_version
        && now.agent_update_error == server.agent_update_error
        && now.tuning_error == server.tuning_error;
    *server = now;
    if !same {
        let Some(fresh) = look(connection, server).await? else {
            return Ok(None);
        };
        helper = fresh;
        if server.newer_agent().is_some() {
            return Ok(None);
        }
    }
    let due = wait.is_none_or(|minutes| {
        let tried = server.agent_update_tried_at;
        tried.is_none_or(|at| at.plus(minutes.minutes()).is_past())
    });
    let mut failure: Option<String> = None;
    let mut updated_now = false;

    // `configure` alone would not finish the installation of the package. The package manager does both.
    if (helper.version < required || helper.unfinished == Some(true)) && due {
        update!(server {
            agent_update_tried_at: Some(laravel::now())
        })
        .await?;
        let from = helper.version;
        *open = true;
        let ran = capture(&*connection.runner, &agent::update()).await?;
        *open = ran.disconnected || ran.timed_out;
        if let Some(after) = ask(connection, server).await? {
            helper = after;
        }
        helper.unfinished.get_or_insert(!ran.succeeded);
        let current = helper.version >= required && helper.unfinished == Some(false);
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
        if server.newer_agent().is_some() {
            return Ok(None);
        }
    }
    // Postinst just tried tuning on an update. Only security failures need an immediate retry.
    let unfinished = helper.unfinished == Some(true);
    let retry_security = !helper.configured && (due || updated_now);
    let retry_tuning = helper.tuning_errors.is_some_and(|count| count > 0) && due && !updated_now && !unfinished;
    if helper.version >= required && (retry_security || retry_tuning) {
        update!(server {
            agent_update_tried_at: Some(laravel::now())
        })
        .await?;
        // An update without an answer stays one.
        let unknown = std::mem::replace(open, true);
        let ran = capture(&*connection.runner, &agent::configure()).await?;
        *open = unknown || ran.disconnected || ran.timed_out;
        if let Some(after) = ask(connection, server).await? {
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
        if server.newer_agent().is_some() {
            return Ok(None);
        }
    }
    save(connection, server, required, helper, failure).await
}

/// `failure` is the reason why a try just failed.
async fn save(
    connection: &Connection,
    server: &mut Server,
    required: (u64, u64, u64),
    helper: Reported,
    failure: Option<String>,
) -> laravel::Result<Option<(u64, u64, u64)>> {
    let unfinished = helper.unfinished == Some(true);
    let error = if helper.version < required {
        Some(format!(
            "sokmo-agent {} is older than the {} this panel needs. {}",
            label(helper.version),
            label(required),
            match &failure {
                Some(reason) => format!("Updating it failed: {reason}"),
                None => "Sokmo updates it automatically and retries every hour.".to_owned(),
            }
        ))
    } else if unfinished {
        Some(format!(
            "sokmo-agent {} {UNFINISHED} {}",
            label(helper.version),
            match &failure {
                Some(reason) => format!("The last try ended with: {reason}"),
                None => "Sokmo tries again every hour.".to_owned(),
            }
        ))
    } else if !helper.configured {
        Some(format!(
            "sokmo-agent {} is installed but its server settings are not applied. {}",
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
    let tuning_error = match helper.tuning_errors {
        Some(0) => None,
        Some(count) => {
            let status = capture(&*connection.runner, &agent::tuning_status()).await?;
            let lines = status.lines.join("\n");
            if status.succeeded && !lines.trim().is_empty() {
                Some(lines)
            } else {
                Some(format!("Could not read details for {count} tuning warnings."))
            }
        }
        None => server.tuning_error.clone(),
    };
    let reboot_window = helper.reboot_window.unwrap_or(server.reboot_window);
    let postgres_restart_pending = helper
        .postgres_restart_pending
        .unwrap_or(server.postgres_restart_pending);
    if reboot_window != server.reboot_window
        || postgres_restart_pending != server.postgres_restart_pending
        || helper.database_unreachable != server.database_unreachable.0
        || server.agent_version.as_deref() != Some(label(helper.version).as_str())
        || server.agent_update_error != error
        || server.tuning_error != tuning_error
    {
        update!(server {
            agent_version: Some(label(helper.version)),
            agent_update_error: error,
            tuning_error,
            reboot_window,
            postgres_restart_pending,
            database_unreachable: helper.database_unreachable,
        })
        .await?;
    }
    if helper.cloudflare_list_lost && server.cloudflare_list.is_some() {
        update!(server {
            cloudflare_list: None::<String>
        })
        .await?;
    }
    if let Some(restart_pending) = helper.database_restart_pending {
        ServerDatabase::query()
            .filter(ServerDatabase::known_state())
            .filter(ServerDatabase::server_id.eq(server.id) & ServerDatabase::restart_pending.eq(!restart_pending))
            .update()
            .restart_pending(restart_pending)
            .await?;
    }
    Ok(Some(helper.version))
}

async fn record(server: &Server, action: &str, succeeded: bool, mut meta: serde_json::Value) -> laravel::Result<()> {
    meta["server_id"] = server.id.into();
    once(create!(AuditLog {
        team_id: server.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action,
        target: &server.name,
        result: if succeeded { "succeeded" } else { "failed" },
        meta: Some(meta),
    }))
    .await?;
    Ok(())
}
