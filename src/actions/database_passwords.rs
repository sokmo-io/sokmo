//! A new password for the login that an app uses for its own database.
//!
//! PostgreSQL knows one password per login, so the app must get the new one at the same moment. Until
//! its health page answered with it, the panel keeps the old password. If the change stops halfway,
//! the old password goes back everywhere unless the app has switched to another database.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use laravel::crypt::Encrypted;
use laravel::db::{self, Builder};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde_json::json;
use sokmo_engine::agent::{DATABASE_PASSWORD_AGENT, DATABASE_TLS_AGENT, ENVIRONMENT_AGENT, RemoteDatabase};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::look::LoginLook;
use sokmo_engine::{DeployOptions, HealthChecker, SiteTarget};
use sokmo_mcp::AppCommand;

use super::environments::NoAppKey;
use super::php_versions::{agent_refusal, at_work, away};
use super::{agent_updates, database_logins, databases, environments, sites, tuning};
use crate::jobs::ChangeDatabasePassword;
use crate::models::{
    ActorType, AuditLog, PasswordChangeState, Runtime, Server, SetupStatus, Site, SitePasswordChange, User,
};
use crate::notifications::{self, notify};
use crate::services::remote::{Connection, Remote};
use crate::services::{commands, site_data};
use crate::support::writes::boxed_transaction;

const PASSWORD_LENGTH: usize = 32;

/// How often a run says that it is alive, and how long a silent one keeps its claim.
const SIGN_OF_LIFE: Duration = Duration::from_secs(10);
const SILENT_SECONDS: i64 = 45;
const SLOW_SECONDS: i64 = 30 * 60;

const SIGN_IN_TRIES: usize = 3;

const UNCHANGED: &str = "Nothing was changed.";
const STOPPED: &str = "Sokmo stopped before the new password was in use.";
const FINISH_ENVIRONMENT: &str = "The change on the Environment tab is not finished. Finish it there, then try again.";
const OTHER_ENVIRONMENT: &str = "The .env on the server has other settings than Sokmo.";

type AgentVersion = (u64, u64, u64);

/// Where the database is, seen from its app.
#[derive(Clone, Copy)]
enum Place {
    Local,
    Server {
        source: IpAddr,
        address: IpAddr,
        public: bool,
    },
}

/// The old password, when it is one that Sokmo made for a database it looks after.
async fn managed_password(site: &Site) -> laravel::Result<Option<String>> {
    let login = database_logins::read(site).await?;
    let password = login
        .filter(|login| login.tunnel && login.user == site.database_name())
        .map(|login| login.password);
    Ok(password.filter(|text| text.len() == PASSWORD_LENGTH && text.bytes().all(|b| b.is_ascii_alphanumeric())))
}

/// Why the site cannot have a new password at all, or not now.
async fn refusal(site: &Site, server: &Server, host: Option<&Server>) -> laravel::Result<Option<String>> {
    if !server.known() || host.is_some_and(|host| !host.known()) {
        return Ok(Some(Server::UNKNOWN.to_owned()));
    }
    if site.setup_status != SetupStatus::Ok || site.current_release_id.is_none() {
        return Ok(Some(
            "Deploy the site first. Its app must run to try the new password.".into(),
        ));
    }
    let managed = managed_password(site).await?;
    let not_writable = database_logins::not_writable(site, managed.as_deref()).await?;
    if not_writable.is_some() {
        return Ok(not_writable);
    }
    if managed.is_none() {
        return Ok(Some(
            "This app does not use the login that Sokmo made, so Sokmo cannot change its password.".into(),
        ));
    }
    let needs = "A new database password needs";
    let old = match host {
        None => agent_refusal(server, needs, DATABASE_PASSWORD_AGENT),
        Some(host) => {
            agent_refusal(server, needs, ENVIRONMENT_AGENT).or_else(|| agent_refusal(host, needs, DATABASE_TLS_AGENT))
        }
    };
    if let Some(reason) = old.or_else(|| away(server)).or_else(|| host.and_then(away)) {
        return Ok(Some(reason));
    }
    if site.environment_pending_at.is_some() || site.revoking_database() {
        return Ok(Some("Wait until the current change of the environment is done.".into()));
    }
    if let Some(reason) = Box::pin(tuning::address_waits(site.id)).await? {
        return Ok(Some(reason.into()));
    }
    if !environment_in_use(site.environment_error.as_deref(), &site.environment_changes.0) {
        return Ok(Some(
            "Some settings on the Environment tab are not in use yet. Restart the app there first.".into(),
        ));
    }
    if let Some(reason) = Box::pin(at_work(server, site)).await? {
        return Ok(Some(reason));
    }
    match host {
        Some(host) => Box::pin(at_work(host, site)).await,
        None => Ok(None),
    }
}

/// Saves the new password and keeps every other change away from the site until it is in use.
pub async fn start(user: &User, site: &Site) -> laravel::Result<SitePasswordChange> {
    rate_limit::attempt(&format!("database:password:{}", site.id), Limit::per_minute(3)).await??;
    let change = boxed_transaction(async || {
        let mut ids = vec![site.server_id];
        ids.extend(site.database_server_id);
        // Always in the same order, so that two presses cannot wait for each other.
        let servers = Server::query()
            .filter(Server::id.is_in(ids) & Server::team_id.eq(site.team_id))
            .order_by(Server::id)
            .lock_for_update()
            .get()
            .await?;
        let mut site = site.lock_for_work(site.team_id).await?;
        crate::actions::site_move::check(&site, "password").await?;
        let find = |id: u64| servers.iter().find(|server| server.id == id);
        let server = find(site.server_id).or_abort(409)?;
        let host = match site.database_server_id {
            Some(id) => Some(find(id).or_abort(409)?),
            None => None,
        };
        if SitePasswordChange::open()
            .filter(SitePasswordChange::site_id.eq(site.id))
            .exists()
            .await?
        {
            invalid!(password => "Sokmo is already working on the password of this database.");
        }
        if let Some(reason) = Box::pin(refusal(&site, server, host)).await? {
            invalid!(password => reason);
        }
        let change = create!(SitePasswordChange {
            site_id: site.id,
            password: Some(laravel::str::random(PASSWORD_LENGTH)),
        })
        .await?;
        update!(site {
            environment_pending_at: laravel::now(),
            environment_claimed: true,
        })
        .await?;
        AuditLog::for_team(
            user,
            site.team_id,
            "site.database_password",
            &site.domain,
            "started",
            None,
        )
        .await?;
        Ok(change)
    })
    .await?;
    dispatch(change.id).await;
    Ok(change)
}

/// Make just this parked change due. The worker still has to claim it and lock the site.
pub async fn retry(site: &Site, change_id: u64) -> laravel::Result<()> {
    super::site_move::check(site, "password").await?;
    let ready = db::transaction(async |_| {
        let mut change = SitePasswordChange::query()
            .filter(SitePasswordChange::site_id.is_in(Site::work_ids()))
            .filter(SitePasswordChange::site_id.eq(site.id))
            .lock_for_update()
            .find_or_fail(change_id)
            .await?;
        if !change.waiting() || change.repair().is_none() {
            return Ok(false);
        }
        update!(change {
            seen_at: None::<Timestamp>
        })
        .await?;
        Ok(true)
    })
    .await?;
    if ready {
        dispatch(change_id).await;
    }
    Ok(())
}

/// The minute's check sends it too, so a queue that is down only delays it.
async fn dispatch(change_id: u64) {
    if let Err(error) = (ChangeDatabasePassword { change_id }).dispatch().await {
        tracing::warn!(change_id, %error, "could not queue the new database password");
    }
}

/// Every minute: takes up what a worker left, tries again to put an old password back, and tells what
/// could not be told.
pub async fn move_along() -> laravel::Result<()> {
    let untold = SitePasswordChange::known()
        .filter(SitePasswordChange::site_id.is_in(Site::work_ids()))
        .filter(SitePasswordChange::to_tell.eq(true))
        .pluck(SitePasswordChange::id)
        .await?;
    for change_id in untold {
        Box::pin(tell(change_id)).await;
    }
    for change in on_known_servers().get().await? {
        if due(&change) {
            dispatch(change.id).await;
        }
    }
    Ok(())
}

/// What a person has to do before the old password can go back, for the page and the alert.
pub fn repair(change: &SitePasswordChange) -> Option<String> {
    let action = change.repair()?;
    // Then the app works with the other database.
    let risk = if action == FINISH_ENVIRONMENT {
        ""
    } else {
        "The app may be without its database. "
    };
    Some(format!("{risk}{action}"))
}

/// The alert about a change that ended badly or is stuck. What the server did is saved by then, so
/// trouble with the alert does not touch the app again.
async fn tell(change_id: u64) {
    let told = db::transaction(async |_| {
        let change = SitePasswordChange::known().lock_for_update().find(change_id).await?;
        let Some(mut change) = change.filter(|change| change.to_tell) else {
            return Ok(());
        };
        let Some(site) = Site::for_job(change.site_id).await? else {
            return Ok(());
        };
        let reason = change.error.clone().unwrap_or_default();
        let notice = if change.finished_at.is_some() {
            notifications::environment_failure(&site, &reason)
        } else if let Some(repair) = repair(&change) {
            let text = format!("{repair} Sokmo tries again every 30 minutes.");
            notifications::database_password_stuck(&site, &text)
        } else {
            let text = format!(
                "{reason} Sokmo could not put the old password back yet, so the app may be without its \
                 database. It tries again by itself."
            );
            notifications::database_password_stuck(&site, &text)
        };
        Box::pin(notify(notice)).await?;
        update!(change {
            to_tell: false,
            told_at: laravel::now(),
        })
        .await?;
        Ok(())
    })
    .await;
    if let Err(error) = told {
        tracing::error!(change_id, %error, "could not tell about a database password");
    }
}

fn due(change: &SitePasswordChange) -> bool {
    let Some(seen) = change.seen_at else {
        return true;
    };
    let quiet = laravel::now().timestamp().as_second() - seen.as_second();
    if change.holds_site {
        return quiet >= SILENT_SECONDS;
    }
    if change.repair().is_some() {
        return quiet >= SLOW_SECONDS;
    }
    // A server that is away for days is not asked every minute.
    let age = laravel::now().timestamp().as_second() - change.created_at.as_second();
    quiet >= (age / 10).clamp(SILENT_SECONDS, SLOW_SECONDS)
}

/// One run of a change. It lost its claim when another run took over.
struct Run {
    change_id: u64,
    claim_id: Uuid,
    site: Site,
    server: Server,
    host: Option<Server>,
    old: String,
    /// `None` when the old password goes back.
    new: Option<String>,
    /// The new password that the server may have, also when the old one goes back.
    tried: Option<String>,
    /// Why the change goes back, from an earlier run.
    reason: Option<String>,
}

enum End {
    Done,
    /// The app has its old password or uses another database.
    Kept {
        reason: String,
        alarm: bool,
    },
    /// The old password is not back everywhere.
    Stuck(String),
}

/// Goes on with a change, unless another run is at it.
pub async fn advance(remote: &dyn Remote, options: &DeployOptions, change_id: u64) -> laravel::Result<()> {
    let Some(run) = Box::pin(claim(change_id)).await? else {
        return Ok(());
    };
    let end = tokio::select! {
        end = Box::pin(run.work(remote, options)) => end?,
        // Another run puts the old password back, so this one must not touch anything any more.
        () = run.stay_alive() => {
            tracing::warn!(change_id, "another run took over the new database password");
            return Ok(());
        }
    };
    Box::pin(run.finish(end)).await
}

fn mine(change_id: u64, claim_id: Uuid) -> Builder<SitePasswordChange> {
    SitePasswordChange::known_open()
        .filter(SitePasswordChange::id.eq(change_id) & SitePasswordChange::claim_id.eq(claim_id))
}

fn on_known_servers() -> Builder<SitePasswordChange> {
    SitePasswordChange::known_open()
        .filter(SitePasswordChange::site_id.is_in(Server::site_ids()))
        .filter(SitePasswordChange::site_id.is_in(Site::work_ids()))
        .filter(SitePasswordChange::site_id.is_in(Server::database_site_ids()))
}

async fn claim(change_id: u64) -> laravel::Result<Option<Run>> {
    let claim_id = laravel::str::uuid();
    let run = db::transaction(async |_| {
        let Some(change) = on_known_servers().find(change_id).await? else {
            return Ok(None);
        };
        let Some(mut site) = Site::for_work().lock_for_update().find(change.site_id).await? else {
            return Ok(None);
        };
        let Some(mut change) = SitePasswordChange::known().lock_for_update().find(change_id).await? else {
            return Ok(None);
        };
        if change.finished_at.is_some() || !due(&change) {
            return Ok(None);
        }
        if !change.holds_site && (site.environment_pending_at.is_some() || Box::pin(environments::busy(&site)).await?) {
            return Ok(None);
        }
        let Some(old) = managed_password(&site).await? else {
            let end = other_database(
                change.error.as_deref().unwrap_or(STOPPED),
                site.environment_error.as_deref(),
                &site.environment_changes.0,
            );
            Box::pin(settle(&mut change, &mut site, &end)).await?;
            return Ok(None);
        };
        // A run that went silent may have done any of its steps. Only going back is right for each.
        let new = match (change.state, &change.password) {
            (PasswordChangeState::Queued, Some(password)) => Some(password.to_string()),
            _ => None,
        };
        let tried = change.password.as_ref().map(|password| password.to_string());
        let server = Server::find_or_fail(site.server_id).await?;
        let host = match site.database_server_id {
            Some(_) => Some(databases::host(&site).await?),
            None => None,
        };
        let reason = change.error.clone();
        update!(change {
            state: if new.is_some() {
                PasswordChangeState::Running
            } else {
                PasswordChangeState::Undoing
            },
            claim_id: Some(claim_id),
            seen_at: laravel::now(),
            holds_site: true,
        })
        .await?;
        update!(site {
            environment_pending_at: laravel::now(),
            environment_claimed: true,
        })
        .await?;
        Ok(Some(Run {
            change_id,
            claim_id,
            site,
            server,
            host,
            old,
            new,
            tried,
            reason,
        }))
    })
    .await?;
    Ok(run)
}

fn environment_in_use(error: Option<&str>, changes: &[String]) -> bool {
    error.is_none() && changes.is_empty()
}

/// Saving a different address changes the panel before the app starts using it.
fn other_database(reason: &str, error: Option<&str>, changes: &[String]) -> End {
    if !environment_in_use(error, changes) {
        let (first, _) = SitePasswordChange::reasons(reason);
        return End::Stuck(format!("{first}\n{FINISH_ENVIRONMENT}"));
    }
    End::Kept {
        reason: "The app uses another database now, so the new password was dropped.".into(),
        alarm: false,
    }
}

/// Ends or parks a change, and gives the site back. The caller holds both rows.
async fn settle(change: &mut SitePasswordChange, site: &mut Site, end: &End) -> laravel::Result<()> {
    update!(site {
        environment_pending_at: None::<Timestamp>,
        environment_claimed: false,
    })
    .await?;
    let (state, error) = match end {
        End::Done => (PasswordChangeState::Done, None),
        End::Kept { reason, .. } => (PasswordChangeState::Kept, Some(reason.clone())),
        End::Stuck(reason) => {
            let repair = SitePasswordChange::reasons(reason).1;
            let untold = change.to_tell || change.told_at.is_none() || repair.is_some() && repair != change.repair();
            update!(change {
                state: PasswordChangeState::Undoing,
                error: Some(reason.clone()),
                holds_site: false,
                claim_id: None::<Uuid>,
                seen_at: laravel::now(),
                to_tell: untold,
            })
            .await?;
            return Ok(());
        }
    };
    update!(change {
        state,
        error: error.clone(),
        password: None::<Encrypted<String>>,
        holds_site: false,
        to_tell: matches!(end, End::Kept { alarm: true, .. }),
        finished_at: laravel::now(),
    })
    .await?;
    create!(AuditLog {
        team_id: site.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "site.database_password",
        target: &site.domain,
        result: if error.is_some() { "failed" } else { "succeeded" },
        meta: error.map(|reason| json!({ "reason": reason })),
    })
    .await?;
    Ok(())
}

/// What is needed to reach every place that has the password.
struct Places {
    app: Connection,
    database: Option<Connection>,
    target: SiteTarget,
    place: Place,
}

/// What came out of setting a password and restarting the app.
enum Switched {
    Restarted,
    /// PostgreSQL has the password, and the app did not start.
    NotRestarted,
    Unknown,
}

impl Run {
    /// Ends only when this run is no longer the one that works on the change.
    async fn stay_alive(&self) {
        loop {
            tokio::time::sleep(SIGN_OF_LIFE).await;
            let seen = update!(mine(self.change_id, self.claim_id) { seen_at: laravel::now() }).await;
            if matches!(seen, Ok(0)) {
                return;
            }
        }
    }

    async fn is_mine(&self) -> bool {
        update!(mine(self.change_id, self.claim_id) { seen_at: laravel::now() })
            .await
            .is_ok_and(|rows| rows == 1)
    }

    async fn work(&self, remote: &dyn Remote, options: &DeployOptions) -> laravel::Result<End> {
        let Some(new) = &self.new else {
            let reason = self.reason.clone().unwrap_or_else(|| STOPPED.into());
            return Ok(Box::pin(self.go_back(remote, options, &reason)).await);
        };
        let unchanged = |reason: String| End::Kept {
            reason: format!("{reason} {UNCHANGED}"),
            alarm: false,
        };
        let places = match Box::pin(self.reach(remote)).await {
            Ok(places) => places,
            Err(reason) => return Ok(unchanged(reason)),
        };
        let signs_in = match Box::pin(self.look(remote, &places)).await {
            Ok(signs_in) => signs_in,
            Err(Look::Unchanged(reason)) => return Ok(unchanged(reason)),
            Err(Look::Closed(reason)) => {
                self.turn_back(&reason).await?;
                return Ok(Box::pin(self.go_back(remote, options, &reason)).await);
            }
        };
        let tried = Box::pin(self.try_new(remote, options, &places, new, signs_in)).await;
        let Err(reason) = tried else {
            return Ok(End::Done);
        };
        self.turn_back(&reason).await?;
        Ok(Box::pin(self.go_back(remote, options, &reason)).await)
    }

    /// Saved first, so that the page says it and a later run knows why.
    async fn turn_back(&self, reason: &str) -> laravel::Result<()> {
        update!(mine(self.change_id, self.claim_id) {
            state: PasswordChangeState::Undoing,
            error: Some(reason),
        })
        .await?;
        Ok(())
    }

    /// Connects to both servers. Nothing is changed for the site.
    async fn reach(&self, remote: &dyn Remote) -> Result<Places, String> {
        let target = self
            .site
            .target()
            .map_err(|_| "The settings of the site are not complete.")?;
        let place = self.place().await?;
        let minimum = match place {
            Place::Local => DATABASE_PASSWORD_AGENT,
            Place::Server { .. } => ENVIRONMENT_AGENT,
        };
        let (app, version) = Box::pin(connect(remote, &self.server, minimum)).await?;
        let app = app.of_site(Some(version), &self.site);
        let mut server = self.server.clone();
        Box::pin(agent_updates::ready_for(&app, &mut server, &self.site)).await?;
        let database = match &self.host {
            Some(host) => Some(Box::pin(connect(remote, host, DATABASE_TLS_AGENT)).await?.0),
            None => None,
        };
        Ok(Places {
            app,
            database,
            target,
            place,
        })
    }

    async fn place(&self) -> Result<Place, String> {
        let Some(host) = &self.host else {
            return Ok(Place::Local);
        };
        let known = databases::tunnel_address(&self.site)
            .await
            .map_err(|_| "Sokmo could not read the address of the database server.")?;
        let (source, address, public) = databases::endpoints(&self.site, &self.server, host)
            .filter(|(_, address, _)| known == Some(*address))
            .ok_or_else(|| format!("The address of {} is not the one that the app uses.", host.name))?;
        Ok(Place::Server {
            source,
            address,
            public,
        })
    }

    /// Checks what can be checked before anything changes, and that the way back works. Returns whether
    /// the app can say by itself that it reaches its database.
    async fn look(&self, remote: &dyn Remote, places: &Places) -> Result<bool, Look> {
        let mut site = self.site.clone();
        environments::take_app_key(&places.app, &mut site)
            .await
            .map_err(|error| {
                let said = key_repair(&error).or_else(|| environments::told(&error));
                Look::Unchanged(
                    said.unwrap_or_else(|| "Sokmo could not read the environment on the server.".to_owned()),
                )
            })?;
        if !up(&*remote.health(), &places.target).await {
            return Err(Look::Unchanged(format!(
                "{} does not answer with 200 now, so Sokmo could not tell whether the app works with a new password.",
                self.site.health_path
            )));
        }
        // The panel can have been restored from an older copy. Then the server has newer settings, and a newer
        // password that must stay.
        let ours = environments::contents(&site);
        environments::replace(&places.app, &site, ours, &[ours], None)
            .await
            .map_err(|error| Look::Unchanged(key_repair(&error).unwrap_or_else(|| write_reason(&error))))?;
        let signs_in = Box::pin(self.signs_in(places)).await;
        let Some(database) = &places.database else {
            let same = commands::agent_database(self.site.id, self.site.database_program(), &self.old)
                .map_err(|_| Look::password(&self.site))?;
            let set = commands::capture(&*places.app.runner, &same).await;
            return match set {
                Ok(set) if set.succeeded => Ok(signs_in),
                _ => Err(Look::password(&self.site)),
            };
        };
        if self.grant(database, places.place, &self.old).await {
            return Ok(signs_in);
        }
        // A grant that fails halfway closes the access. Then the app needs it back.
        let status = RemoteDatabase::Status {
            site: self.site.database_identity(),
            queue: false,
        };
        let open = match status.command() {
            Ok(status) => commands::capture(&*database.runner, &status)
                .await
                .is_ok_and(|out| out.succeeded),
            Err(_) => false,
        };
        Err(if open {
            Look::password(&self.site)
        } else {
            Look::Closed(format!(
                "{} did not take a password, and its access may be closed.",
                self.site.database_program().name()
            ))
        })
    }

    /// `migrate:status` reads the database, which the health page of an app may not do.
    async fn signs_in(&self, places: &Places) -> bool {
        if self.site.runtime == Runtime::Go {
            return false;
        }
        let command = site_data::app_command(&places.target, places.app.agent(), AppCommand::MigrateStatus);
        commands::capture(&*places.app.runner, &command)
            .await
            .is_ok_and(|out| out.succeeded)
    }

    async fn grant(&self, database: &Connection, place: Place, password: &str) -> bool {
        let Place::Server {
            source,
            address,
            public,
        } = place
        else {
            return false;
        };
        let grant = RemoteDatabase::Grant {
            site: self.site.database_identity(),
            password: password.to_owned(),
            source,
            address,
            public,
        };
        match grant.command() {
            Ok(grant) => commands::capture(&*database.runner, &grant)
                .await
                .is_ok_and(|out| out.succeeded),
            Err(_) => false,
        }
    }

    async fn try_new(
        &self,
        remote: &dyn Remote,
        options: &DeployOptions,
        places: &Places,
        new: &str,
        signs_in: bool,
    ) -> Result<(), String> {
        // The app key may have come from the server a moment ago.
        let site = Site::find_or_fail(self.site.id)
            .await
            .map_err(|_| "Sokmo could not read the environment.")?;
        let environment = with_password(&site, &self.old, new);
        environments::replace(&places.app, &site, &environment, &[environments::contents(&site)], None)
            .await
            .map_err(write_failure)?;
        // Too late after another run took over: that one puts the old password back.
        if !self.is_mine().await {
            return Err(STOPPED.into());
        }
        match Box::pin(self.switch(places, new)).await {
            Switched::Restarted => {}
            Switched::NotRestarted => return Err("The app did not restart with the new password.".into()),
            Switched::Unknown => return Err("The new password could not be set.".into()),
        }
        if !Box::pin(self.opens(places, new, options)).await {
            return Err("PostgreSQL did not take the new password.".into());
        }
        if !comes_up(&*remote.health(), options, &places.target).await {
            return Err(format!(
                "With the new password, {} did not answer with 200.",
                self.site.health_path
            ));
        }
        if signs_in && !Box::pin(self.signs_in(places)).await {
            return Err("With the new password, the app could not open its database.".into());
        }
        Ok(())
    }

    /// Whether PostgreSQL on the app's own server takes the password at its network address, where people
    /// arrive through the SSH tunnel. An app that comes over the socket works with a wrong one too.
    async fn opens(&self, places: &Places, password: &str, options: &DeployOptions) -> bool {
        if !matches!(places.place, Place::Local) || self.site.database_program() != DatabaseKind::Postgresql {
            return true;
        }
        for _ in 0..SIGN_IN_TRIES {
            match databases::sign_in(&places.app, &places.target, "127.0.0.1", password).await {
                LoginLook::Ok => return true,
                LoginLook::RefusedPassword | LoginLook::DoesNotExist => return false,
                // Every connection may be in use for a moment.
                _ => tokio::time::sleep(options.health_interval).await,
            }
        }
        false
    }

    /// The database gets the password and the app restarts, with as little as possible in between.
    async fn switch(&self, places: &Places, password: &str) -> Switched {
        let cached = match commands::cache_environment(&places.target) {
            // An app may ask its database meanwhile, which does not have the password yet.
            Some(cache) => commands::capture(&*places.app.runner, &cache)
                .await
                .is_ok_and(|out| out.succeeded),
            None => true,
        };
        let local = match &places.database {
            Some(database) => {
                if !self.grant(database, places.place, password).await {
                    return Switched::Unknown;
                }
                None
            }
            None => Some(password),
        };
        let kind = self.site.database_program();
        let Ok(command) = commands::use_database_password(&places.target, kind, local, cached) else {
            return Switched::Unknown;
        };
        let Ok(out) = commands::capture(&*places.app.runner, &command).await else {
            return Switched::Unknown;
        };
        if sites::refresh_units(&places.app, &self.site).await.is_err() {
            tracing::warn!(
                site_id = self.site.id,
                "could not refresh unit states after a new database password"
            );
        }
        let said = |marker: &str| out.lines.iter().any(|line| line.trim() == marker);
        if local.is_some() && !said(commands::PASSWORD_SET) {
            return Switched::Unknown;
        }
        if said(commands::APP_RESTARTED) {
            Switched::Restarted
        } else if said(commands::APP_NOT_RESTARTED) {
            Switched::NotRestarted
        } else {
            Switched::Unknown
        }
    }

    /// Puts the old password into every place, however far the change came.
    async fn go_back(&self, remote: &dyn Remote, options: &DeployOptions, reason: &str) -> End {
        let stuck = || End::Stuck(reason.to_owned());
        let Ok(places) = Box::pin(self.reach(remote)).await else {
            return stuck();
        };
        let Ok(site) = Site::find_or_fail(self.site.id).await else {
            return stuck();
        };
        let old = environments::contents(&site);
        let new = self.tried.as_deref().map(|new| with_password(&site, &self.old, new));
        // Nobody knows which of the two is there.
        let known: Vec<&str> = std::iter::once(old).chain(new.as_deref()).collect();
        if let Err(error) = environments::replace(&places.app, &site, old, &known, None).await {
            return blocked(reason, &error);
        }
        let (reason, _) = SitePasswordChange::reasons(reason);
        let restarted = match Box::pin(self.switch(&places, &self.old)).await {
            Switched::Restarted => true,
            Switched::NotRestarted => false,
            Switched::Unknown => return End::Stuck(reason.to_owned()),
        };
        if restarted && comes_up(&*remote.health(), options, &places.target).await {
            return End::Kept {
                reason: format!("{reason} The old password is back, and the app works with it."),
                alarm: false,
            };
        }
        End::Kept {
            reason: format!(
                "{reason} The old password is back in {} and in the environment, but the app does not answer. \
                 Look at its logs.",
                self.site.database_program().name()
            ),
            alarm: true,
        }
    }

    /// The end is saved first and by itself, so that the site is free. Then comes the alert.
    async fn finish(&self, end: End) -> laravel::Result<()> {
        db::transaction(async |_| {
            let mut site = Site::query().lock_for_update().find_or_fail(self.site.id).await?;
            let Some(mut change) = mine(self.change_id, self.claim_id).lock_for_update().first().await? else {
                return Ok(());
            };
            if let (End::Done, Some(new)) = (&end, &self.new) {
                let environment = with_password(&site, &self.old, new);
                update!(site {
                    environment_retired: environments::retired_by(&site, &environment),
                    environment: environment.as_str()
                })
                .await?;
            }
            Box::pin(settle(&mut change, &mut site, &end)).await
        })
        .await?;
        Box::pin(tell(self.change_id)).await;
        Ok(())
    }
}

/// Setup and Environment have their own retry buttons. The Database tab needs just one instruction.
fn key_repair(error: &laravel::Error) -> Option<String> {
    let action = match error.downcast_ref::<NoAppKey>()? {
        NoAppKey::Unsure(line) => {
            format!("Write APP_KEY line {line} of shared/.env as APP_KEY=value with nothing after it")
        }
        NoAppKey::Several(line) => {
            format!("Keep only the correct APP_KEY=value in shared/.env (conflict on line {line})")
        }
        NoAppKey::TooLong(line) => {
            let at = line
                .map(|n| format!("line {n}"))
                .unwrap_or_else(|| "the APP_KEY line".into());
            format!("Rewrite {at} of shared/.env as APP_KEY=value (too long to read)")
        }
        NoAppKey::Unreadable => "Check who owns shared/.env and let the app read it".into(),
        NoAppKey::Link => "Replace the link at shared/.env with the app’s own file".into(),
        NoAppKey::SiteUser | NoAppKey::Moves => return None,
    };
    Some(format!("{action}, then try again."))
}

fn write_failure(error: laravel::Error) -> String {
    if let Some(repair) = key_repair(&error) {
        return format!("Sokmo could not write the new password to shared/.env.\n{repair}");
    }
    write_reason(&error)
}

fn write_reason(error: &laravel::Error) -> String {
    if error.is::<environments::EnvNotKnown>() {
        return format!("{OTHER_ENVIRONMENT} Copy them to the Environment tab, then try again.");
    }
    environments::told(error).unwrap_or_else(|| "Sokmo could not write the environment on the server.".into())
}

fn blocked(reason: &str, error: &laravel::Error) -> End {
    let (first, repair) = SitePasswordChange::reasons(reason);
    if let Some(action) = key_repair(error) {
        return End::Stuck(format!("{first}\n{action}"));
    }
    if repair.is_some()
        && let Some(failure) = error.downcast_ref::<environments::WriteFailure>()
        // Another write is over soon, and the line still needs its repair.
        && !matches!(failure, environments::WriteFailure::Busy)
    {
        return End::Stuck(format!("{first}\n{failure}"));
    }
    if error.is::<environments::EnvNotKnown>() {
        // A repair can leave a different key. The database may still have the new password.
        if repair.is_some() {
            return End::Stuck(format!(
                "{first}\nCopy the settings from the server to the Environment tab and save them, then try again."
            ));
        }
        return End::Kept {
            reason: format!(
                "{first} {OTHER_ENVIRONMENT} So Sokmo left them and the password of the database as they \
                 are. Copy them to the Environment tab."
            ),
            alarm: true,
        };
    }
    // A transient failure does not resolve an earlier repair or make it a new cause for an alert.
    End::Stuck(reason.to_owned())
}

enum Look {
    Unchanged(String),
    Closed(String),
}

impl Look {
    fn password(site: &Site) -> Self {
        Self::Unchanged(format!(
            "{} did not take a password from Sokmo.",
            site.database_program().name()
        ))
    }
}

/// People put the password into other settings too, such as a second address with a pool. It is random
/// and 32 characters long, so it cannot be a part of anything else.
fn with_password(site: &Site, old: &str, new: &str) -> String {
    environments::contents(site).replace(old, new)
}

/// Also says which agent the server has.
async fn connect(
    remote: &dyn Remote,
    server: &Server,
    minimum: AgentVersion,
) -> Result<(Connection, AgentVersion), String> {
    let connection = remote
        .connect(server)
        .await
        .map_err(|_| format!("Sokmo could not connect to {}.", server.name))?;
    let mut server = server.clone();
    let version = Box::pin(agent_updates::keep_current_now(&connection, &mut server, minimum)).await;
    match version {
        Ok(Some(version)) if version >= minimum => Ok((connection, version)),
        Ok(_) => Err(server.newer_agent().unwrap_or_else(|| {
            format!(
                "A new database password needs sokmo-agent {}.{}.{} or later on {}.",
                minimum.0, minimum.1, minimum.2, server.name
            )
        })),
        Err(_) => Err(format!("Sokmo could not reach the agent on {}.", server.name)),
    }
}

async fn up(health: &dyn HealthChecker, target: &SiteTarget) -> bool {
    health
        .check(&target.health_url())
        .await
        .is_ok_and(|answer| answer.is_up())
}

async fn comes_up(health: &dyn HealthChecker, options: &DeployOptions, target: &SiteTarget) -> bool {
    let started = Instant::now();
    loop {
        if up(health, target).await {
            return true;
        }
        if started.elapsed() >= options.health_timeout {
            return false;
        }
        tokio::time::sleep(options.health_interval).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confirmed_database_switch_ends_even_a_repair() {
        for reason in [STOPPED, "Stopped.\nRepair the key."] {
            assert!(matches!(
                other_database(reason, None, &[]),
                End::Kept { alarm: false, .. }
            ));
        }
    }

    #[test]
    fn an_unconfirmed_database_switch_keeps_the_password_with_or_without_a_repair() {
        for reason in [STOPPED, "Stopped.\nRepair the key."] {
            for end in [
                other_database(reason, Some("Restarted but /up returned 500"), &[]),
                other_database(reason, None, &["DATABASE_URL".into()]),
            ] {
                let End::Stuck(text) = end else {
                    panic!("the server may still use the old login")
                };
                assert_eq!(
                    SitePasswordChange::reasons(&text).1,
                    Some("The change on the Environment tab is not finished. Finish it there, then try again.")
                );
            }
        }
    }

    #[test]
    fn a_repair_is_replaced_only_by_a_different_repair() {
        let line = NoAppKey::Unsure("4".into()).into();
        let End::Stuck(first) = blocked(STOPPED, &line) else {
            panic!()
        };
        let End::Stuck(second) = blocked(&first, &line) else {
            panic!()
        };
        assert_eq!(second, first);
        let End::Stuck(changed) = blocked(&second, &NoAppKey::Several("7".into()).into()) else {
            panic!()
        };
        assert!(changed.contains("line 7") && !changed.contains("line 4"));
        let End::Stuck(later) = blocked(&changed, &laravel::Error::msg("private-output")) else {
            panic!()
        };
        assert_eq!(later, changed);
        let End::Stuck(moved) = blocked(&later, &NoAppKey::Moves.into()) else {
            panic!()
        };
        assert_eq!(moved, changed);
    }

    #[test]
    fn a_known_write_failure_replaces_the_instruction_for_the_repaired_line() {
        use environments::WriteFailure;
        for failure in [WriteFailure::FullDisk, WriteFailure::ReadOnly] {
            let expected = failure.to_string();
            let error = failure.into();
            let End::Stuck(text) = blocked("Stopped.\nRepair APP_KEY line 4.", &error) else {
                panic!("the password still needs to go back");
            };
            assert_eq!(text, format!("Stopped.\n{expected}"));
        }
    }

    #[test]
    fn another_write_leaves_the_instruction_for_the_repaired_line() {
        let reason = "Stopped.\nRepair APP_KEY line 4.";
        let End::Stuck(text) = blocked(reason, &environments::WriteFailure::Busy.into()) else {
            panic!("the password still needs to go back");
        };
        assert_eq!(text, reason);
    }

    #[test]
    fn different_settings_after_a_repair_need_copying_from_the_server() {
        let End::Stuck(text) = blocked("Stopped.\nRepair the key.", &environments::EnvNotKnown.into()) else {
            panic!("the password still needs to go back");
        };
        assert!(text.contains("Copy the settings from the server to the Environment tab and save"));
        assert!(!text.contains("Repair the key"));
    }

    #[test]
    fn a_bad_line_on_the_new_write_does_not_leave_repair_advice_after_rollback() {
        let reason = write_failure(NoAppKey::Unsure("4".into()).into());
        let (first, _) = SitePasswordChange::reasons(&reason);
        assert!(!first.contains("APP_KEY=value") && !first.contains("retry"));
    }

    #[test]
    fn the_way_back_names_only_what_a_person_can_repair() {
        for (error, expected) in [
            (NoAppKey::Unsure("4".into()).into(), "APP_KEY line 4"),
            (NoAppKey::Several("7".into()).into(), "line 7"),
            (NoAppKey::TooLong(Some(4)).into(), "line 4"),
            (NoAppKey::TooLong(None).into(), "too long"),
            (NoAppKey::Unreadable.into(), "Check who owns shared/.env"),
            (NoAppKey::Link.into(), "link at shared/.env"),
            (NoAppKey::SiteUser.into(), ""),
            (NoAppKey::Moves.into(), ""),
            (environments::NoAnswer.into(), ""),
            (laravel::Error::msg("private-output"), ""),
        ] {
            let End::Stuck(text) = blocked(STOPPED, &error) else {
                panic!("the password still needs to go back");
            };
            if expected.is_empty() {
                assert_eq!(text, STOPPED);
            } else {
                assert!(text.contains(expected), "missing {expected}");
                assert!(text.ends_with("then try again."));
            }
        }
    }
}
