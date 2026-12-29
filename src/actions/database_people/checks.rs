//! Closing a site's login may have closed its personal logins too, even when the answer was lost.

use laravel::cache;
use laravel::model::{create, update};
use laravel::validation::invalid;
use serde_json::json;
use sokmo_engine::agent;
use sokmo_engine::copies::LOGIN_INVENTORY_AGENT;
use sokmo_engine::database::DatabaseKind;

use super::{BUSY, SWITCHING, alone, diary, locked};
use crate::actions::{database_copies, databases, log_sources};
use crate::models::{ActorType, AuditLog, LoginProblem, Server, Site, SiteDatabaseLogin, User};
use crate::services::commands;
use crate::services::remote::Remote;
use crate::support::writes::boxed_transaction;

pub(crate) async fn after_setup(remote: &dyn Remote, site: &Site, reopened: bool) {
    if !site.uses_program() || site.database_program() != DatabaseKind::Postgresql || site.database_login_open {
        return;
    }
    if let Err(error) = Box::pin(pending(remote, site, reopened)).await {
        tracing::warn!(site_id = site.id, %error, "could not confirm the personal database logins");
    }
}

async fn pending(remote: &dyn Remote, site: &Site, reopened: bool) -> laravel::Result<()> {
    // Save the uncertainty before reading the rows or trying the lock. Setup will clear its own flag.
    let here = || SiteDatabaseLogin::site_id.eq(site.id);
    if reopened {
        let current = boxed_transaction(async || {
            let latest = databases::lock_placement(site).await?;
            if !same_database(site, &latest) {
                return Ok(false);
            }
            SiteDatabaseLogin::query()
                .filter(here() & SiteDatabaseLogin::ready_at.is_not_null() & SiteDatabaseLogin::problem.is_null())
                .update()
                .problem(LoginProblem::Unconfirmed)
                .await?;
            Ok(true)
        })
        .await?;
        if !current {
            return Ok(());
        }
    }
    let mut rows = SiteDatabaseLogin::query().filter(here());
    if !reopened {
        rows = rows.filter(SiteDatabaseLogin::problem.eq(LoginProblem::Unconfirmed));
    }
    let before = rows.get().await?;
    if !before.is_empty() {
        let work = async |turn: &cache::Lock| Box::pin(check(turn, remote, site, &before)).await;
        Box::pin(alone(site.id, work)).await?;
    }
    Ok(())
}

fn same_database(site: &Site, latest: &Site) -> bool {
    latest.database_server_id == site.database_server_id && latest.database_identity() == site.database_identity()
}

pub enum Answer {
    Present,
    Gone,
    OldAgent(String),
    Unknown,
}

pub async fn again(
    user: &User,
    remote: &dyn Remote,
    site: &Site,
    login: &SiteDatabaseLogin,
) -> laravel::Result<Answer> {
    let work = async |turn: &cache::Lock| {
        let site = boxed_transaction(async || {
            let (site, switch) = locked(site).await?;
            // The logins do not depend on which database the site uses, so a switch with an unknown end is no reason.
            if switch.is_some_and(|switch| !switch.unseen_switch()) {
                invalid!(login => SWITCHING);
            }
            if site.login_missing() {
                invalid!(login => "Run site setup again before checking this login.");
            }
            Ok(site)
        })
        .await?;
        let current = SiteDatabaseLogin::query()
            .filter(SiteDatabaseLogin::site_id.eq(site.id))
            .find_or_fail(login.id)
            .await?;
        if current.problem != Some(LoginProblem::Unconfirmed) || current.ready_at.is_none() {
            invalid!(login => "This login no longer needs a check. Look at the list again.");
        }
        let answer = Box::pin(check(turn, remote, &site, std::slice::from_ref(&current)))
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(site_id = site.id, %error, "could not check the personal database login");
                Answer::Unknown
            });
        let result = match answer {
            Answer::Present | Answer::Gone => "succeeded",
            _ => "failed",
        };
        diary(user, &site, &current, "site.database_login.check", result).await?;
        Ok(answer)
    };
    let Some(answer) = Box::pin(alone(site.id, work)).await? else {
        invalid!(login => BUSY);
    };
    Ok(answer)
}

async fn check(
    turn: &cache::Lock,
    remote: &dyn Remote,
    site: &Site,
    before: &[SiteDatabaseLogin],
) -> laravel::Result<Answer> {
    let server = if site.database_server_id.is_some() {
        Box::pin(databases::host(site)).await?
    } else {
        Server::find_or_fail(site.server_id).await?
    };
    let connection = remote.connect_for_poll(&server).await?;
    let found = Box::pin(database_copies::ask(&connection, site, None)).await;
    let Some(names) = found.ok().and_then(|answer| answer.logins_for(&site.database_name())) else {
        tracing::warn!(site_id = site.id, "no complete list of personal database logins");
        let version = commands::require(&connection, &agent::version())
            .await
            .ok()
            .and_then(|report| agent::parse_version(&report.lines.join("\n")))
            .or_else(|| log_sources::agent_version(&server));
        return Ok(if version.is_some_and(|version| version < LOGIN_INVENTORY_AGENT) {
            Answer::OldAgent(server.name)
        } else {
            Answer::Unknown
        });
    };
    if !turn.refresh().await? {
        tracing::warn!(site_id = site.id, "lost the lock on the database logins");
        return Ok(Answer::Unknown);
    }
    Box::pin(record(site, before, &names)).await
}

async fn record(site: &Site, before: &[SiteDatabaseLogin], names: &[String]) -> laravel::Result<Answer> {
    boxed_transaction(async || {
        let latest = databases::lock_placement(site).await?;
        if !same_database(site, &latest) {
            return Ok(Answer::Unknown);
        }
        let rows = SiteDatabaseLogin::query()
            .filter(SiteDatabaseLogin::site_id.eq(site.id))
            .lock_for_update()
            .get()
            .await?;
        let mut answer = Answer::Unknown;
        for mut login in rows {
            // A replacement may have the same name, or the login may have just finished.
            let unchanged = |old: &SiteDatabaseLogin| {
                old.id == login.id
                    && old.username == login.username
                    && old.ready_at == login.ready_at
                    && old.problem == login.problem
            };
            if !before.iter().any(unchanged) {
                continue;
            }
            let present = names.contains(&login.username);
            answer = if present { Answer::Present } else { Answer::Gone };
            let problem = (!present).then_some(LoginProblem::Gone);
            if login.problem == problem {
                continue;
            }
            update!(login { problem }).await?;
            if !present {
                create!(AuditLog {
                    team_id: latest.team_id,
                    actor_type: ActorType::Sokmo,
                    actor_name: "Sokmo",
                    action: "site.database_login.gone",
                    target: &latest.domain,
                    result: "succeeded",
                    meta: json!({"login": login.label, "username": login.username, "access": login.access}),
                })
                .await?;
            }
        }
        Ok(answer)
    })
    .await
}
