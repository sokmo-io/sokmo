use std::pin::Pin;

use laravel::config::Section;
use laravel::container::Inject;
use laravel::db;
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use laravel::str::Uuid;
use laravel::time::ToSpan;
use serde_json::json;
use sokmo_engine::{DeployOptions, SiteTarget, agent};

use crate::actions::environments::NotSaved;
use crate::actions::{agent_updates, database_people, environments, health, site_alerts, site_keys, sites};
use crate::config::sokmo::Sokmo;
use crate::models::{ActorType, AuditLog, Server, Site};
use crate::notifications;
use crate::services::{
    commands,
    remote::{Connection, Remote},
};

#[derive(Queueable)]
pub struct PushEnvironment {
    #[serde(alias = "site")]
    pub site_id: u64,
    #[serde(default)]
    pub environment_id: Uuid,
}

#[derive(Default)]
struct Outcome {
    restart_attempted: bool,
    restarted: bool,
    health: Option<i32>,
    error: Option<String>,
    /// The change of `DATABASE_URL` is over and the old address can stay.
    old_url: bool,
    /// `.env` on the server has the old address again, also when the app may still run with the new one.
    old_file: bool,
    /// The app did not start again with the old address, so it may still run with the new one.
    not_back: bool,
    /// The change was only an `APP_KEY`, and the server had another one that stays.
    nothing_new: bool,
}

impl PushEnvironment {
    pub const TIMEOUT_MINUTES: i64 = 20;
}

#[job(name = "sites.push_environment", queue = "high", tries = 1, timeout = PushEnvironment::TIMEOUT_MINUTES.minutes())]
impl PushEnvironment {
    async fn handle(self, remote: Inject<dyn Remote>, config: Section<Sokmo>) -> laravel::Result<()> {
        Box::pin(self.run(&*remote, &config.deploy_options())).await.map(drop)
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        Box::pin(self.finish(
            Outcome::failed("The environment job stopped. Check the site and retry."),
            true,
        ))
        .await
    }
}

/// What came of a write, for a change that goes on after it.
pub(crate) struct Applied {
    pub error: Option<String>,
    pub restarted: bool,
}

impl PushEnvironment {
    /// Writes the saved environment now. `None` when it is not this one's turn, or no longer.
    pub(crate) async fn run(self, remote: &dyn Remote, options: &DeployOptions) -> laravel::Result<Option<Applied>> {
        let Some(mut site) = Box::pin(self.claim()).await? else {
            return Ok(None);
        };
        let mut outcome = Outcome::default();
        // Without its type: with those of the jobs that wait for this one, it is too deep for the compiler.
        let write: Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> =
            Box::pin(apply(remote, options, &mut site, &mut outcome));
        outcome.error = write.await.err();
        let applied = Applied {
            error: outcome.error.clone(),
            restarted: outcome.restarted,
        };
        Box::pin(self.finish(outcome, true)).await?;
        // The app can reach its database at another address now, and the tunnel goes there too.
        if site.ssh_keys_synced_version < site.ssh_keys_version {
            site_keys::send_later(&site).await;
        }
        Ok(Some(applied))
    }

    async fn claim(&self) -> laravel::Result<Option<Site>> {
        db::transaction(async |_| {
            let Some(mut site) = Server::work_sites()
                .filter(Site::known_runtime())
                .lock_for_update()
                .find(self.site_id)
                .await?
            else {
                return Ok(None);
            };
            if crate::actions::site_move::reason(&site).await?.is_some() {
                Self {
                    site_id: site.id,
                    environment_id: self.environment_id,
                }
                .dispatch()
                .delay(1.minutes())
                .await?;
                return Ok(None);
            }
            // Jobs queued before the migration carried only the site's id. A newer save wins.
            if self.environment_id.is_nil() {
                if site.environment_id.is_some()
                    || site.setup_status != crate::models::SetupStatus::Ok
                    || environments::busy(&site).await?
                {
                    return Ok(None);
                }
            } else if site.environment_id != Some(self.environment_id)
                || site.environment_pending_at.is_none()
                || site.environment_claimed
            {
                return Ok(None);
            }
            update!(site {
                environment_id: self.environment_id,
                environment_claimed: true,
                environment_pending_at: laravel::now(),
            })
            .await?;
            Ok(Some(site))
        })
        .await
    }

    pub(crate) async fn dispatch_failed(&self) -> laravel::Result<()> {
        self.finish(
            Outcome::failed("Could not queue the environment update. Check the queue and retry."),
            false,
        )
        .await
    }

    async fn finish(&self, outcome: Outcome, claimed: bool) -> laravel::Result<()> {
        db::transaction(async |_| {
            let Some(mut site) = Site::for_work()
                .filter(Site::id.eq(self.site_id) & Site::environment_id.eq(self.environment_id))
                .filter(Site::environment_pending_at.is_not_null() & Site::environment_claimed.eq(claimed))
                .lock_for_update()
                .first()
                .await?
            else {
                return Ok(());
            };
            outcome.record(&mut site).await
        })
        .await?;
        Box::pin(site_alerts::tell()).await;
        Ok(())
    }

    pub(crate) async fn record_failure(site: &mut Site, reason: &str) -> laravel::Result<()> {
        Outcome::failed(reason).record(site).await
    }
}

impl Outcome {
    fn failed(reason: &str) -> Self {
        Self {
            error: Some(reason.to_owned()),
            ..Self::default()
        }
    }

    fn restored(&mut self, answer: &Result<Option<health::Checked>, ()>) -> &'static str {
        self.old_url = answer.is_ok();
        self.old_file = true;
        self.not_back = !matches!(answer, Ok(Some(_)));
        match answer {
            Err(()) => {
                "The old one is back in shared/.env, but the server did not answer while the app restarted, \
                        so the app may still use the new one. To keep the old one, save it again in a few minutes."
            }
            Ok(Some(check)) if check.result.as_ref().is_ok_and(|answer| answer.is_up()) => {
                "The old one is back, and the app works with it."
            }
            Ok(Some(_)) => "The old one is back, but the app does not answer. Check the site logs.",
            Ok(None) => {
                "The old one is back in shared/.env, but the app did not restart with it, so it may still use the \
                        new one. Check the site logs. To keep the old one, save it again."
            }
        }
    }

    fn changes(&self, keys: &[String]) -> Vec<String> {
        if (self.nothing_new || self.restarted) && self.error.is_none() {
            Vec::new()
        } else if self.error.is_some() && self.old_url {
            keys.iter().filter(|key| *key != "DATABASE_URL").cloned().collect()
        } else {
            keys.to_vec()
        }
    }

    /// The state and its line in the Diary, for a transaction. `site_alerts::tell` comes after it.
    async fn record(&self, site: &mut Site) -> laravel::Result<()> {
        if let Some(reason) = &self.error {
            environments::cancel_revoke(site).await?;
            site_alerts::owe(notifications::environment_failure(site, reason)).await?;
        }
        let nothing_new = self.nothing_new && self.error.is_none();
        let kept = vec!["APP_KEY".to_owned()];
        let keys = if nothing_new {
            &kept
        } else {
            &site.environment_changes.0
        };
        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "env.update",
            target: &site.domain,
            result: if nothing_new || self.error.is_some() {
                "failed"
            } else {
                "succeeded"
            },
            meta: json!({
                "site_id": site.id, "keys": keys, "key": environments::diary_keys(keys),
                "restart": site.environment_restart,
                "restart_attempted": self.restart_attempted, "restarted": self.restarted,
                "health": self.health,
                "reason": if nothing_new { Some(OTHER_APP_KEY) } else { self.error.as_deref() },
            }),
        })
        .await?;
        let changes = self.changes(keys);
        if changes.is_empty() {
            update!(site {
                environment_before: None::<String>
            })
            .await?;
        }
        update!(site {
            environment_pending_at: None::<laravel::time::Timestamp>,
            environment_claimed: false,
            environment_error: self.error.clone(),
            environment_changes: changes,
            database_address_new: site.database_address_new && !self.restarted,
            database_switch_open: site.database_switch_open && !self.old_url && !self.old_file,
        })
        .await?;
        if nothing_new {
            update!(site {
                environment_id: None::<Uuid>
            })
            .await?;
        }
        Ok(())
    }
}

const OTHER_APP_KEY: &str = "The server has another APP_KEY, and Sokmo kept that one.";

// Never copy SSH output into the Diary or notifications. Even a failed write can echo .env.
async fn apply(
    remote: &dyn Remote,
    options: &DeployOptions,
    site: &mut Site,
    outcome: &mut Outcome,
) -> Result<(), String> {
    let switches = environments::switches_database(site);
    outcome.old_url =
        switches && !site.database_switch_open && environments::with_pending_url(site) != environments::contents(site);
    let mut server = Server::query()
        .filter(Server::id.eq(site.server_id) & Server::team_id.eq(site.team_id))
        .first_or_fail()
        .await
        .map_err(|_| "Could not load the site's server.")?;
    if server.switch_holds_work() {
        return Err("Wait for the agent switch to finish and retry.".into());
    }
    let connection = remote
        .connect(&server)
        .await
        .map_err(|_| "Could not connect to the server, so nothing was written. Check SSH and retry.")?;
    Box::pin(agent_updates::ready_for(&connection, &mut server, site)).await?;
    let mut version = None;
    if (site.environment_restart || switches) && connection.agent() {
        let found = agent_updates::keep_current_now(&connection, &mut server, agent::ENVIRONMENT_AGENT).await;
        version = found.ok().flatten().filter(|found| *found >= agent::ENVIRONMENT_AGENT);
        if version.is_none() || server.agent_update_error.is_some() {
            return Err(server.newer_agent().unwrap_or_else(|| {
                "Restart requires a configured sokmo-agent 0.10.0 or later. Check the server page and retry.".into()
            }));
        }
    }
    let connection = connection.of_site(version, site);
    let reopened = Box::pin(environments::open_own_login(remote, site)).await?;
    let done = Box::pin(deliver(remote, options, &connection, site, outcome)).await;
    if reopened && done.is_ok() {
        Box::pin(database_people::checks::after_setup(remote, site, true)).await;
    } else if reopened && outcome.old_url && !outcome.not_back {
        Box::pin(environments::close_own_login(remote, site)).await;
    }
    done
}

async fn deliver(
    remote: &dyn Remote,
    options: &DeployOptions,
    connection: &Connection,
    site: &mut Site,
    outcome: &mut Outcome,
) -> Result<(), String> {
    // Before the file is written: what another restart starts would read it already.
    let mut turn = sites::Turn::wait(site)
        .await
        .map_err(|_| "Another restart of this site may still run. Nothing was changed. Retry in a few minutes.")?;
    let done = if environments::switches_database(site) {
        Box::pin(switch_database(remote, options, connection, site, outcome, &mut turn)).await
    } else if site.environment_restart {
        Box::pin(write_and_restart(remote, connection, site, outcome, &mut turn)).await
    } else {
        Box::pin(write(remote, connection, site, outcome, &mut turn)).await
    };
    turn.give_back().await;
    done
}

async fn write(
    remote: &dyn Remote,
    connection: &Connection,
    site: &mut Site,
    outcome: &mut Outcome,
    turn: &mut sites::Turn,
) -> Result<(), String> {
    let asked = !site.environment_changes.0.is_empty();
    let said = |error: laravel::Error| {
        environments::told(&error).unwrap_or_else(|| {
            "Could not write shared/.env. Check APP_KEY and file permissions, then retry.".to_owned()
        })
    };
    // A login that is closed does not come back, so what can stop the write comes first.
    let seen = Box::pin(environments::take_app_key(connection, site))
        .await
        .map_err(said)?;
    let host = site.database_server_id;
    if site.pending_database_url.is_some() {
        Box::pin(environments::replace_database_url(remote, site))
            .await
            .map_err(
                |_| "Could not revoke managed database access. Check the SSH tunnel and database server, then retry.",
            )?;
    }
    let closed = host.is_some() && site.database_server_id.is_none();
    Box::pin(turn.put(connection, site, Some(seen), environments::whole))
        .await
        .map_err(|failure| {
            let said = said(failure.into_error());
            if closed {
                format!("The old database login is closed already. {said}")
            } else {
                said
            }
        })?;
    outcome.nothing_new = asked && site.environment_changes.0.is_empty();
    Ok(())
}

async fn write_and_restart(
    remote: &dyn Remote,
    connection: &Connection,
    site: &mut Site,
    outcome: &mut Outcome,
    turn: &mut sites::Turn,
) -> Result<(), String> {
    Box::pin(write(remote, connection, site, outcome, turn)).await?;
    let target = site
        .target()
        .map_err(|_| "Check the site settings before restarting.")?;
    let command = commands::restart_environment(&target, connection.agent());
    outcome.restart_attempted = true;
    let restarted = turn.run(&*connection.runner, &command).await;
    outcome.restarted = restarted.as_ref().is_ok_and(|answer| answer.succeeded);
    if sites::refresh_units(connection, site).await.is_err() {
        tracing::warn!(
            site_id = site.id,
            "Could not refresh unit states after the environment update"
        );
    }
    if turn.lost() {
        return Err(
            "Saved .env, but the server did not answer while the app restarted. Check the site, and retry in a few \
             minutes if it still has the old settings."
                .into(),
        );
    }
    if !outcome.restarted {
        return Err("Saved .env but the unit restart failed. Check the site logs and retry.".into());
    }
    let status = health::check_once(site, &*remote.health())
        .await
        .map_err(|_| "Restarted but could not record the health check.")?;
    outcome.health = Some(status);
    match status {
        200 => Ok(()),
        0 => Err(format!("Restarted but {} did not respond.", site.health_path)),
        code => Err(format!("Restarted but {} returned HTTP {code}.", site.health_path)),
    }
}

const SWITCH_BUSY: &str =
    "Sokmo could not get a turn to restart the app. The database change is still open. Retry in a few minutes.";

/// The old login ends last, when the app answers with the new address. Until then there is a way back.
async fn switch_database(
    remote: &dyn Remote,
    options: &DeployOptions,
    connection: &Connection,
    site: &mut Site,
    outcome: &mut Outcome,
    turn: &mut sites::Turn,
) -> Result<(), String> {
    let target = site
        .target()
        .map_err(|_| "Check the site settings before restarting.")?;
    let previous = Box::pin(write_database_url(connection, site, outcome, turn)).await?;
    turn.keep_or_wait(site).await.map_err(|_| SWITCH_BUSY)?;
    outcome.restart_attempted = true;
    // The app may have started with the new address and saved data there, so the old one does not go back.
    let Ok(answer) = restart_and_check(remote, options, connection, &target, turn).await else {
        return Err(
            "The server did not answer while the app restarted, so Sokmo does not know which database it uses. The \
             new address stays. Retry in a few minutes."
                .into(),
        );
    };
    let code = answer
        .as_ref()
        .map(|check| check.result.as_ref().map_or(0, |answer| i32::from(answer.status)));
    outcome.health = code;
    let failed =
        match code {
            Some(200) => {
                outcome.restarted = true;
                environments::keep_pending_url(site)
                    .await
                    .map_err(|_| "The app uses its new database, but Sokmo could not save the address. Retry.")?;
                record(connection, site, answer).await;
                return Box::pin(environments::replace_database_url(remote, site)).await.map_err(|_| {
                "The app uses its new database, but Sokmo could not close the old login. Check the database server \
                 and retry."
                    .into()
            });
            }
            Some(0) => format!("{} did not respond", site.health_path),
            Some(code) => format!("{} returned HTTP {code}", site.health_path),
            None => "the app did not restart".to_owned(),
        };
    if matches!(previous, PreviousSwitch::Applied) {
        outcome.restarted = answer.is_some();
        record(connection, site, answer).await;
        return Err(format!(
            "The app uses its new database, but {failed}. Check the site logs and retry."
        ));
    }
    if matches!(previous, PreviousSwitch::Open) {
        outcome.restarted = answer.is_some();
        record(connection, site, answer).await;
        return Err(format!(
            "An earlier change of DATABASE_URL was cut off, and now {failed}. The app may have saved data in its new \
             database already, so Sokmo keeps the new address. Check the site logs and retry, or enter the address \
             that the app must use."
        ));
    }
    let with = match site.pending_database_url.as_deref() {
        Some(url) if !url.is_empty() => "With the new DATABASE_URL",
        _ => "Without DATABASE_URL",
    };
    if let Err(reason) = Box::pin(put_back(connection, site, turn)).await {
        record(connection, site, answer).await;
        return Err(format!("{with}, {failed}. {reason}"));
    }
    turn.keep_or_wait(site).await.map_err(|_| SWITCH_BUSY)?;
    let answer = restart_and_check(remote, options, connection, &target, turn).await;
    let reason = outcome.restored(&answer);
    record(connection, site, answer.ok().flatten()).await;
    Err(format!("{with}, {failed}. {reason}"))
}

async fn restart_and_check(
    remote: &dyn Remote,
    options: &DeployOptions,
    connection: &Connection,
    target: &SiteTarget,
    turn: &mut sites::Turn,
) -> Result<Option<health::Checked>, ()> {
    let command = commands::restart_environment(target, connection.agent());
    let restarted = turn.run(&*connection.runner, &command).await;
    if turn.lost() {
        return Err(());
    }
    if !restarted.is_ok_and(|answer| answer.succeeded) {
        return Ok(None);
    }
    Ok(Some(health::wait_for_app(target, &*remote.health(), options).await))
}

enum PreviousSwitch {
    None,
    /// The app may have saved data in the new database.
    Open,
    /// The app already uses the new address. The old login may be closed.
    Applied,
}

async fn write_database_url(
    connection: &Connection,
    site: &mut Site,
    outcome: &mut Outcome,
    turn: &mut sites::Turn,
) -> Result<PreviousSwitch, String> {
    let seen = Box::pin(environments::take_app_key(connection, site))
        .await
        .map_err(|error| {
            environments::told(&error).unwrap_or_else(|| {
                "Could not read APP_KEY on the server. Nothing was changed. Check the server and retry.".to_owned()
            })
        })?;
    let old = environments::contents(site);
    let previous = if environments::with_pending_url(site) == old {
        PreviousSwitch::Applied
    } else if site.database_switch_open {
        PreviousSwitch::Open
    } else {
        environments::begin_switch(site)
            .await
            .map_err(|_| "Could not begin the change of DATABASE_URL. Nothing was changed. Retry.")?;
        PreviousSwitch::None
    };
    outcome.old_url = false;
    let written = Box::pin(turn.put(connection, site, Some(seen), environments::with_pending_url));
    if let Err(failure) = written.await {
        // A scheduled command may already have read the new address.
        outcome.old_url = matches!(failure, NotSaved::Unchanged(_)) && matches!(previous, PreviousSwitch::None);
        return Err(database_write_failed(failure));
    }
    Ok(previous)
}

fn database_write_failed(failure: NotSaved) -> String {
    let (state, fallback) = if matches!(failure, NotSaved::Unchanged(_)) {
        (
            "Could not write shared/.env. The app was not restarted and runs as before.",
            "Check the disk and the file permissions, then retry.",
        )
    } else {
        (
            "Sokmo could not confirm the write to shared/.env. The app may already have read the new settings.",
            "Retry the change of DATABASE_URL in a few minutes.",
        )
    };
    let reason = environments::told(&failure.into_error()).unwrap_or_else(|| fallback.to_owned());
    format!("{state} {reason}")
}

async fn put_back(connection: &Connection, site: &mut Site, turn: &mut sites::Turn) -> Result<(), String> {
    // The health check can outlast the turn. Even the write must wait for the next one.
    turn.keep_or_wait(site).await.map_err(|_| SWITCH_BUSY)?;
    let old = |site: &Site| environments::contents(site).to_owned();
    turn.put(connection, site, None, old).await.map_err(restore_failed)
}

fn restore_failed(failure: NotSaved) -> String {
    // After a lost connection the "old" file is the one with the new address. Those words would mislead here.
    let reason = Some(failure.into_error())
        .filter(|error| !error.is::<environments::EnvCutOff>())
        .and_then(|error| environments::told(&error))
        .unwrap_or_else(|| "Check the server and retry.".to_owned());
    format!("Sokmo could not put the old DATABASE_URL back, so the app may be without its database. {reason}")
}

async fn record(connection: &Connection, site: &Site, answer: Option<health::Checked>) {
    let units = sites::refresh_units(connection, site).await.map(drop);
    let health = match answer {
        Some(answer) => health::record_one(site, answer).await.map(drop),
        None => Ok(()),
    };
    if let Err(error) = units.and(health) {
        tracing::warn!(site_id = site.id, %error, "could not record the site after a new DATABASE_URL");
    }
}

#[cfg(test)]
mod tests {
    use super::{NotSaved, Outcome, database_write_failed, environments, restore_failed};

    #[test]
    fn a_database_write_reports_a_known_app_key_problem_but_never_an_arbitrary_error() {
        let before = "Could not write shared/.env. The app was not restarted and runs as before.";
        let unknown = NotSaved::Unchanged(laravel::Error::msg("APP_KEY=private-output"));
        assert_eq!(
            database_write_failed(unknown),
            format!("{before} Check the disk and the file permissions, then retry.")
        );
        let link = environments::NoAppKey::Link;
        let expected = format!("{before} {link}");
        assert_eq!(database_write_failed(NotSaved::Unchanged(link.into())), expected);
    }

    #[test]
    fn a_failed_restore_keeps_the_database_warning_and_the_safe_reason() {
        let warning = "Sokmo could not put the old DATABASE_URL back, so the app may be without its database.";
        let unknown = NotSaved::Uncertain(laravel::Error::msg("APP_KEY=private-output"));
        assert_eq!(
            restore_failed(unknown),
            format!("{warning} Check the server and retry.")
        );
        let link = environments::NoAppKey::Link;
        let expected = format!("{warning} {link}");
        assert_eq!(restore_failed(NotSaved::Unchanged(link.into())), expected);
    }

    #[test]
    fn losing_the_restart_on_the_way_back_leaves_database_url_to_retry() {
        let mut outcome = Outcome::failed("The app did not answer.");
        let keys = vec!["DATABASE_URL".to_owned(), "REGION".to_owned()];
        let reason = outcome.restored(&Err(()));
        assert!(reason.contains("may still use"));
        assert_eq!(outcome.changes(&keys), keys);

        let reason = outcome.restored(&Ok(None));
        assert!(reason.contains("may still use") && reason.contains("save it again"));
        assert_eq!(outcome.changes(&keys), ["REGION"]);
    }
}
