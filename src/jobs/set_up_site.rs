use laravel::container::Inject;
use laravel::model::{create, update};
use laravel::queue::{Attempt, Queueable, job};
use laravel::{cache, db, prelude::*};
use serde_json::json;
use sokmo_engine::agent::ENVIRONMENT_AGENT;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::look::LoginLook;
use sokmo_engine::{RemoteCommand, SitePlan, SiteSetupOutcome, SiteTarget, SiteTemplates, StepEvent, run_site_setup};

use crate::actions::database_programs::{self, Standing};
use crate::actions::log_sources::agent_version;
use crate::actions::site_protection::{self, ForSetup};
use crate::actions::sites::Turn;
use crate::actions::{
    agent_updates, databases, environments, kept_databases, php_versions, restore_tests, site_changes, site_redis,
};
use crate::models::{ActorType, AuditLog, Deployment, Server, ServerStatus, SetupStatus, Site, SiteDatabase, SiteMove};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};
use crate::support::redact::Redactor;
use crate::support::writes::boxed_transaction;

/// Puts a new site on its server: the PHP version of a Laravel PHP site, a database and its user, the systemd units, the web server's file, the scheduler's timer, and the first `shared/.env`.
///
/// It shares the site's lock with deploys: while a deploy is queued or running it waits and tries
/// again, longer than a deploy can hold the site, and no deploy starts while it runs. A setup that fails is not repeated.
#[derive(Queueable)]
pub struct SetUpSite {
    #[serde(rename = "site")]
    pub site_id: u64,
}

#[job(name = "sites.set_up", queue = "high", tries = 640, max_errors = 1, timeout = SetUpSite::TIMEOUT_MINUTES.minutes(), unique_for = (SetUpSite::TIMEOUT_MINUTES + 10).minutes())]
impl SetUpSite {
    fn unique_id(&self) -> u64 {
        self.site_id
    }

    async fn handle(self, remote: Inject<dyn Remote>, attempt: &Attempt) -> laravel::Result<()> {
        let Some(site) = Site::for_job(self.site_id).await? else {
            return Ok(());
        };
        if !Box::pin(can_start(&site)).await? {
            return Ok(());
        }
        let site = match Box::pin(claim(site.server_id, site.id, attempt.number())).await? {
            Claim::Taken(site) => site,
            Claim::Busy => {
                attempt.release(SetUpSite::AGAIN_SECONDS.seconds());
                return Ok(());
            }
            Claim::Over => return Ok(()),
        };
        // Boxed, and in parts: the setup is large enough to overflow a worker thread's stack in debug builds.
        Box::pin(run(&*remote, site)).await
    }

    /// Only a setup that still waits ends here. One that started reports its own end.
    pub async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        db::transaction(async |_| {
            let Some(mut site) = Server::setup_sites()
                .filter(Site::known_runtime())
                .lock_for_update()
                .find(self.site_id)
                .await?
            else {
                return Ok(());
            };
            if site.setup_waiting_at.is_none() || site.setup_status == SetupStatus::Unknown {
                return Ok(());
            }
            give_up_waiting(&mut site, STAYED_BUSY).await
        })
        .await
    }
}

const STAYED_BUSY: &str =
    "Other work on this site did not end in time, so its last changes are not on the server yet. Retry the setup.";

/// Ends a setup that waited for its turn and never got it.
pub(crate) async fn give_up_waiting(site: &mut Site, reason: &str) -> laravel::Result<()> {
    update!(site {
        setup_status: SetupStatus::Failed,
        setup_waiting_at: None::<laravel::time::Timestamp>,
        setup_error: Some(reason),
        setup_error_code: None::<String>,
    })
    .await?;
    create!(AuditLog {
        team_id: site.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "site.setup",
        target: &site.domain,
        result: "failed",
        meta: json!({ "reason": reason }),
    })
    .await?;
    Ok(())
}

enum Claim {
    Taken(Box<Site>),
    /// Something else works on the site, and its end does not start a setup.
    Busy,
    Over,
}

/// Marks the setup as running, unless something else works on the site.
async fn claim(server_id: u64, site_id: u64, attempt: u32) -> laravel::Result<Claim> {
    boxed_transaction(async || {
        let server = Server::query()
            .filter(Server::id.eq(server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let Some(mut site) = Site::for_work().lock_for_update().find(site_id).await? else {
            return Ok(Claim::Over);
        };

        let deploying = Deployment::query()
            .filter(Deployment::site_id.eq(site_id))
            .filter(Deployment::active())
            .exists()
            .await?;
        // The end of an agent switch sends a first or failed setup again, but not a change of a site.
        let switching = server.switch_holds_work();
        if site.setup_status.is_busy() && !site.removing() {
            return Ok(Claim::Over);
        }
        if site.removing() || site.finish_removal().is_some() || (switching && site.setup_status != SetupStatus::Ok) {
            update!(site {
                setup_waiting_at: None::<laravel::time::Timestamp>
            })
            .await?;
            return Ok(Claim::Over);
        }
        if site.server_id != server.id {
            return Ok(Claim::Busy);
        }
        if deploying
            || switching
            || site.environment_pending_at.is_some()
            || site.revoking_database()
            || site_changes::running(site_id).await?
        {
            if site.setup_waiting_at.is_none() {
                update!(site {
                    setup_waiting_at: laravel::now()
                })
                .await?;
            }
            // Retry a short move once. After that recovery has the waiting setup.
            if attempt > 1 && SiteMove::open().filter(SiteMove::site_id.eq(site_id)).exists().await? {
                return Ok(Claim::Over);
            }
            return Ok(Claim::Busy);
        }

        update!(site {
            setup_waiting_at: None::<laravel::time::Timestamp>,
            setup_status: SetupStatus::Running,
            setup_held: false,
            setup_started_at: laravel::now(),
            setup_error: None::<String>,
            setup_error_code: None::<String>,
        })
        .await?;

        Ok(Claim::Taken(Box::new(site)))
    })
    .await
}

impl SetUpSite {
    /// Up to 15 minutes of it are for PHP, when the server is busy with another job first.
    pub const TIMEOUT_MINUTES: i64 = 35;

    /// Between two of the 640 tries. Together they are longer than `DEPLOY_LOST_AFTER_MINUTES`.
    pub const AGAIN_SECONDS: i64 = 15;

    pub(crate) async fn stage(site: &Site) -> Option<String> {
        if matches!(site.setup_status, SetupStatus::Running | SetupStatus::Failed) {
            cache::get(&format!("site-setup:{}", site.public_id))
                .await
                .ok()
                .flatten()
        } else {
            None
        }
    }
}

async fn can_start(site: &Site) -> laravel::Result<bool> {
    // A site on a server that is still provisioning waits: provisioning sets it up when it ends.
    let server = Server::find_or_fail(site.server_id).await?;
    if server.known_status() != ServerStatus::Ready || server.unknown_for(site).await?.is_some() {
        return Ok(false);
    }
    // So does one whose database program is being installed: the end of that sends the setup again.
    Ok(!matches!(
        database_programs::standing(site).await?,
        Standing::Installing | Standing::Unknown
    ))
}

async fn run(remote: &dyn Remote, mut site: Box<Site>) -> laravel::Result<()> {
    Box::pin(restore_tests::make_way_for(remote, &site)).await;
    let new_login =
        site.database_server_id.is_some() && (site.database_network.is_none() || site.database_login_unsure);
    let reopened = site.database_login_unsure && site.login_missing();
    let result = Box::pin(set_up_with_a_name(remote, &mut site)).await;
    if result.is_ok() {
        Box::pin(crate::actions::database_people::checks::after_setup(
            remote, &site, reopened,
        ))
        .await;
    }
    let site = Box::pin(end(remote, site.id, result)).await?;
    site_redis::after_setup(site.id).await;
    if new_login && site.ssh_keys_version > site.ssh_keys_synced_version {
        let _ = Box::pin(crate::actions::site_keys::sync(remote, &site)).await;
    }
    Ok(())
}

/// Tries other names when the server has its first one already.
async fn set_up_with_a_name(remote: &dyn Remote, site: &mut Site) -> laravel::Result<()> {
    let mut result = Box::pin(set_up(remote, site)).await;
    let mut tried = kept_databases::Tried::default();
    for _ in 0..kept_databases::TRIES {
        let Err(error) = &result else { break };
        match Box::pin(kept_databases::take_next_name(remote, site, error, &mut tried)).await {
            Ok(true) => result = Box::pin(set_up(remote, site)).await,
            Ok(false) => break,
            Err(error) => {
                tracing::warn!(site_id = site.id, %error, "could not take another name for the database");
                break;
            }
        }
    }
    result
}

fn failure_code(error: &laravel::Error, kind: DatabaseKind) -> Option<&'static str> {
    if kind == DatabaseKind::Postgresql && error.is::<databases::WaitsForRestart>() {
        Some(databases::POSTGRES_RESTART)
    } else if error.is::<database_programs::InstallationFailed>() {
        Some(database_programs::DATABASE_INSTALL)
    } else if error.is::<databases::DatabaseHostKey>() {
        Some("database_host_key")
    } else if matches!(
        error.downcast_ref(),
        Some(sokmo_engine::RunnerError::HostKeyMismatch { .. })
    ) {
        Some("app_host_key")
    } else {
        None
    }
}

/// Closes what a failed setup opened, and saves how it ended.
async fn end(remote: &dyn Remote, site_id: u64, result: laravel::Result<()>) -> laravel::Result<Box<Site>> {
    let mut site = Site::find_or_fail(site_id).await?;
    // A later file or environment failure must not leave a new site reachable. Closing the login would also take
    // back the address that a restart has to bind, so then the next setup goes on with it.
    if result
        .as_ref()
        .is_err_and(|error| !error.is::<databases::WaitsForRestart>())
        && !site.may_be_running()
        && site.database_login_unsure
        && site.database_network.is_some()
        && let Err(error) = Box::pin(crate::actions::databases::undo_setup(remote, &mut site)).await
    {
        tracing::warn!(site_id = site.id, %error, "could not revoke the database grant of a failed setup");
        // The site keeps what `undo_setup` saved before it asked the server.
        site = Site::find_or_fail(site.id).await?;
    }

    let removal_begun = result.as_ref().is_err_and(|error| error.is::<RemovalBegun>());
    let setup_error_code = result
        .as_ref()
        .err()
        .and_then(|error| failure_code(error, site.database_program()));
    let reason = result
        .err()
        .map(|error| Redactor::for_site(&site).redact(&error.to_string()));
    let told = match &reason {
        Some(reason) if removal_begun => Some(reason.clone()),
        Some(reason) => Some(databases::with_warning(&site, reason).await),
        None => None,
    };
    boxed_transaction(async || {
        let mut site = Site::query().lock_for_update().find_or_fail(site.id).await?;
        update!(site {
            setup_status: if reason.is_some() {
                SetupStatus::Failed
            } else {
                SetupStatus::Ok
            },
            arrival_reset: site.arrival_reset && reason.is_some(),
            horizon_there: site.horizon || (site.horizon_there && reason.is_some()),
            setup_started_at: None::<laravel::time::Timestamp>,
            setup_error: reason.clone(),
            setup_error_code,
            removal_begun: removal_begun.then_some(true).or(site.removal_begun),
            // A panel that went back to an older database does not know of the removal.
            removal_error: site
                .removal_error
                .clone()
                .or(removal_begun.then(|| Site::FINISH_REMOVAL.to_owned())),
            // The setup made the login and tried it.
            database_login_unsure: site.database_login_unsure && reason.is_some(),
        })
        .await?;
        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "site.setup",
            target: &site.domain,
            result: if reason.is_some() { "failed" } else { "succeeded" },
            meta: told.as_ref().map_or(json!({}), |reason| json!({ "reason": reason })),
        })
        .await?;
        Ok(())
    })
    .await?;
    Ok(Box::new(site))
}

// Progress is best effort. A cache outage must never stop the setup.
async fn progress(site: &Site, stage: &str) {
    let _ = cache::put(&format!("site-setup:{}", site.public_id), stage, 60.minutes()).await;
}

async fn set_up(remote: &dyn Remote, site: &mut Site) -> laravel::Result<()> {
    progress(site, "connect").await;
    let mut server = Server::find_or_fail(site.server_id).await?;
    if server.known_status() != ServerStatus::Ready {
        return Err(laravel::Error::msg(format!(
            "{} is not provisioned yet. Sokmo sets the site up once it is.",
            server.name
        )));
    }

    match database_programs::standing(site).await? {
        Standing::Unknown => return Err(laravel::Error::msg(crate::models::ProgramState::UPDATE)),
        Standing::Missing(reason) => return Err(reason),
        Standing::Installing | Standing::Ready => {}
    }

    let target = site.target()?;
    let connection = remote.connect(&server).await?;
    Box::pin(crate::actions::agent_updates::ready_for(&connection, &mut server, site))
        .await
        .map_err(laravel::Error::msg)?;
    let connection = connection.of_site(None, site);
    Box::pin(crate::actions::cloudflare::before_site(&connection, server.id, site)).await?;
    if let Some(version) = target.php {
        progress(site, "php").await;
        Box::pin(php_versions::install(&connection, &server.name, site, version)).await?;
    }
    let mut turn = if site.may_be_running() {
        Some(Turn::wait(site).await?)
    } else {
        None
    };
    let result = Box::pin(configure(remote, site, server, connection, target, &mut turn))
        .await
        .map_err(removal_refused);
    if let Some(turn) = turn {
        turn.give_back().await;
    }
    result
}

async fn configure(
    remote: &dyn Remote,
    site: &mut Site,
    mut server: Server,
    connection: Connection,
    target: SiteTarget,
    turn: &mut Option<Turn>,
) -> laravel::Result<()> {
    // Apply restarts running units. Install trust and push the upgraded URL first.
    // A login that is not sure is made again below, like that of a new site.
    // An app that has another database by now needs neither.
    let existing_public =
        site.database_network.as_deref() == Some("public") && !site.database_login_unsure && !site.database_login_open;
    if existing_public {
        progress(site, "database").await;
        Box::pin(crate::actions::databases::refresh_public(
            remote,
            &mut server,
            &connection,
            site,
        ))
        .await?;
        if connection.agent() {
            Box::pin(agent_files(&connection, site, turn)).await?;
        }
    }
    progress(site, "account").await;

    if connection.agent() {
        let applied = if site_protection::in_setup(&connection, &server, site) {
            Box::pin(apply_protected(&connection, &server, site, &target, turn)).await
        } else {
            Box::pin(apply(&connection, &server, site, &target, None, turn)).await
        };
        applied.map_err(|error| number_taken(&server, error))?;
    } else {
        let account = sokmo_engine::site::root_account(
            &target,
            &site.public_id.to_string(),
            server.role.provisioning()?.needs("postgresql"),
        )?;
        commands::require(&connection, &account).await?;
    }
    if !existing_public {
        Box::pin(ensure_database(remote, &mut server, &connection, site)).await?;
    }

    if !connection.agent() {
        progress(site, "files").await;
        Box::pin(root_files(&connection, site, &target, existing_public, turn)).await?;
    } else if !existing_public {
        progress(site, "files").await;
        Box::pin(agent_files(&connection, site, turn)).await?;
    }
    Box::pin(use_new_address(&connection, &mut server, site, &target, turn)).await
}

async fn root_files(
    connection: &Connection,
    site: &mut Site,
    target: &SiteTarget,
    existing_public: bool,
    turn: &mut Option<Turn>,
) -> laravel::Result<()> {
    let environment = environments::add_baseline(site).await?;
    if existing_public {
        Box::pin(push(connection, site, turn)).await?;
    }
    let templates = SiteTemplates::from_dir(
        &laravel::config().app.base_path.join("ops/templates"),
        connection.target.web_server,
    )
    .map_err(|error| laravel::Error::msg(format!("Sokmo could not read its site templates: {error}")))?;
    let files = templates.render(target, sokmo_engine::WORKER_STOP_SECS, None)?;
    let plan = SitePlan::new(&connection.target, target, &files, Some(environment))?;

    install_files(connection, site, &plan, turn).await?;

    if existing_public {
        return Ok(());
    }
    progress(site, "environment").await;
    // The plan writes `.env` only when the server has none; writing it again keeps the server in
    // step with the panel when the setup runs a second time.
    Box::pin(push_again(connection, site, turn)).await
}

/// The new address is in `.env` now. A restart may have waited for the panel to learn which release is live.
async fn use_new_address(
    connection: &Connection,
    server: &mut Server,
    site: &mut Site,
    target: &SiteTarget,
    turn: &mut Option<Turn>,
) -> laravel::Result<()> {
    let Some(turn) = turn else { return Ok(()) };
    // After a deploy that was cut off, there may be nothing to start. The next deploy brings the address then.
    if site.release_unknown() || !site.database_address_new {
        return Ok(());
    }
    if connection.agent() && agent_version(server).is_none_or(|version| version < ENVIRONMENT_AGENT) {
        let version = Box::pin(agent_updates::keep_current_now(connection, server, ENVIRONMENT_AGENT)).await?;
        if version.is_none_or(|version| version < ENVIRONMENT_AGENT) {
            return Err(laravel::Error::msg(server.newer_agent().unwrap_or_else(|| {
                format!(
                    "The database has a new address, and the app needs a restart to use it. For that, {} needs \
                     sokmo-agent 0.10.0 or later. See Updates on its server page, then retry setup.",
                    server.name
                )
            })));
        }
    }
    turn.keep_or_wait(site).await?;
    let restart = commands::restart_environment(target, connection.agent());
    let restarted = turn.run(&*connection.runner, &restart).await;
    if turn.lost() {
        return Err(laravel::Error::msg(
            "The database has a new address, and the server did not answer while the app restarted to use it. Retry \
             setup in a few minutes.",
        ));
    }
    if !restarted.is_ok_and(|answer| answer.succeeded) {
        return Err(laravel::Error::msg(
            "The database has a new address, but the app did not restart to use it. Check the site logs, then retry \
             setup.",
        ));
    }
    environments::all_in_use(site, false).await
}

async fn install_files(
    connection: &Connection,
    site: &Site,
    plan: &SitePlan,
    turn: &mut Option<Turn>,
) -> laravel::Result<()> {
    if turn.is_none() {
        if let SiteSetupOutcome::Failed { reason, .. } =
            run_site_setup(plan, &*connection.runner, &mut |_: StepEvent| {}).await
        {
            return Err(laravel::Error::msg(reason));
        }
        return Ok(());
    }
    for command in plan.commands() {
        setup_command(connection, site, command, turn).await?;
    }
    Ok(())
}

async fn setup_command(
    connection: &Connection,
    site: &Site,
    command: &RemoteCommand,
    turn: &mut Option<Turn>,
) -> laravel::Result<()> {
    match (turn, command.key.as_str()) {
        (Some(turn), "site.directories") => {
            turn.keep_or_wait(site).await?;
            turn.directories(connection, command).await
        }
        (Some(turn), "site.units" | "site.apply") => {
            turn.keep_or_wait(site).await?;
            turn.require(connection, command).await
        }
        _ => commands::require(connection, command).await.map(drop),
    }
}

async fn push(connection: &Connection, site: &mut Site, turn: &mut Option<Turn>) -> laravel::Result<()> {
    match turn {
        Some(turn) => {
            turn.keep_or_wait(site).await?;
            Box::pin(turn.put(connection, site, None, environments::whole))
                .await
                .map_err(environments::NotSaved::into_error)
        }
        None => environments::push(connection, site).await,
    }
}

/// The first file is on the server by now, so what stops this step must not sound as if nothing were there.
async fn push_again(connection: &Connection, site: &mut Site, turn: &mut Option<Turn>) -> laravel::Result<()> {
    push(connection, site, turn)
        .await
        .map_err(|error| match environments::told(&error) {
            Some(said) => laravel::Error::msg(format!("The first shared/.env is there already. {said}")),
            None => error,
        })
}

#[derive(Debug, thiserror::Error)]
#[error("{}", Site::FINISH_REMOVAL)]
struct RemovalBegun;

/// Every command that changes a site is refused in these words once its removal has begun.
fn removal_refused(error: laravel::Error) -> laravel::Error {
    match error.to_string().contains(": Site removal in progress") {
        true => RemovalBegun.into(),
        false => error,
    }
}

/// Agents before 0.17 say it in other words.
fn number_taken(server: &Server, error: laravel::Error) -> laravel::Error {
    let said = error.to_string();
    if ![sokmo_engine::agent::NUMBER_TAKEN, "Site identity changed"]
        .iter()
        .any(|words| said.contains(words))
    {
        return error;
    }
    laravel::Error::msg(format!(
        "{} has another site under the number of this one, and Sokmo did not change that site. This happens after the \
         panel went back to an older database. Remove this site and add it again: it then gets another number.",
        server.name
    ))
}

/// Together with its protection. The visit of the server can be sending that now, so this waits for its turn.
async fn apply_protected(
    connection: &Connection,
    server: &Server,
    site: &mut Site,
    target: &SiteTarget,
    restart: &mut Option<Turn>,
) -> laravel::Result<()> {
    let turn = &site_protection::turn(site)?;
    let work = turn.block(5.minutes()).get(async || {
        let protection = Box::pin(ForSetup::of(turn, server, site)).await?;
        Box::pin(protection.before(connection, site)).await?;
        Box::pin(apply(connection, server, site, target, Some(&protection), restart)).await?;
        Box::pin(protection.after(connection, site)).await
    });
    Box::pin(work).await.map_err(|error| {
        if error.is::<cache::LockTimeout>() {
            return laravel::Error::msg("Sokmo is still working on the protection of this site. Try the setup again.");
        }
        error
    })
}

async fn apply(
    connection: &Connection,
    server: &Server,
    site: &mut Site,
    target: &SiteTarget,
    protection: Option<&ForSetup<'_>>,
    turn: &mut Option<Turn>,
) -> laravel::Result<()> {
    let apply = sokmo_engine::agent::apply(
        site.shared_with.map(|id| id.to_string()),
        site.public_id.to_string(),
        target,
        connection.target.web_server,
        agent_version(server),
    )?;
    // The 0.7.5 helper on app-only hosts refuses site operations until upgraded.
    let mut result = setup_command(connection, site, &apply, turn).await;
    if let (Some(protection), Err(error)) = (protection, &result)
        && Box::pin(protection.put_back(connection, site, &error.to_string())).await?
    {
        result = setup_command(connection, site, &apply, turn).await;
    }
    if server.role == crate::models::ServerRole::App
        && result.as_ref().is_err_and(|error| {
            error
                .to_string()
                .contains("Site operations need an App + database server")
        })
    {
        commands::require(connection, &sokmo_engine::agent::update()).await?;
        setup_command(connection, site, &apply, turn).await?;
    } else {
        result?;
    }
    Ok(())
}

async fn agent_files(connection: &Connection, site: &mut Site, turn: &mut Option<Turn>) -> laravel::Result<()> {
    let environment = environments::add_baseline(site).await?;
    let directories = sokmo_engine::site::agent_directories(&site.target()?, environment)?;
    setup_command(connection, site, &directories, turn).await?;
    progress(site, "environment").await;
    push_again(connection, site, turn).await
}

async fn ensure_database(
    remote: &dyn Remote,
    server: &mut Server,
    connection: &Connection,
    site: &mut Site,
) -> laravel::Result<()> {
    if !site.uses_program() || site.database_login_open {
        return Ok(());
    }
    if !site.login_missing() && site.databases().exists().await? && !lost_database_url(site).await? {
        return Ok(());
    }
    progress(site, "database").await;
    if site.database_server_id.is_some() {
        Box::pin(databases::create(remote, server, connection, site)).await
    } else {
        Box::pin(create_database(connection, server, site)).await
    }
}

/// Whether the setup made the database and stopped before it saved the address. A site that went live
/// without the key does so on purpose.
async fn lost_database_url(site: &Site) -> laravel::Result<bool> {
    if site.database_server_id.is_some() || site.environment_keys().iter().any(|key| key == "DATABASE_URL") {
        return Ok(false);
    }
    let live = site.deployments().filter(Deployment::worked()).exists().await?;
    Ok(!live)
}

/// The site's role and database, once. The password goes into `DATABASE_URL` and nowhere else. A second
/// run gives the role a new password.
///
/// The app comes over the socket of PostgreSQL when its own Linux user really gets in there. The agent sets
/// that up, so a server without one keeps the network address.
async fn create_database(connection: &Connection, server: &mut Server, site: &mut Site) -> laravel::Result<()> {
    let kind = site.database_program();
    if !connection.agent() && kind != DatabaseKind::Postgresql {
        return Err(laravel::Error::msg(format!(
            "Switch {} to the Sokmo agent first. A site with {} needs it.",
            server.name,
            kind.name()
        )));
    }
    Box::pin(crate::actions::databases::ready_for(connection, server, kind)).await?;
    let name = site.database_name();
    let password = laravel::str::random(32);
    let owner = site.public_id.to_string();
    let command = if connection.agent() {
        commands::agent_database(site.id, kind, &password)?
    } else {
        commands::create_database(&name, &password, &owner)?
    };
    let created = commands::capture(&*connection.runner, &command).await?;
    if !created.succeeded {
        let reason = created.last_line().replace(&password, "[redacted]");
        return Err(laravel::Error::msg(format!(
            "Creating the database {name} failed with {}: {reason}",
            created.exit
        )));
    }

    let socket = kind == DatabaseKind::Postgresql
        && connection.agent()
        && databases::sign_in(connection, &site.target()?, databases::SOCKET_FOLDERS[0], &password).await
            == LoginLook::Ok;
    let url = if socket {
        databases::socket_url(&name, &password)
    } else {
        databases::url(kind, &name, &password, std::net::Ipv4Addr::LOCALHOST.into())
    };
    Box::pin(db::transaction(async |_| {
        let old = environments::before_address(site).await?;
        Box::pin(environments::set_database_url(site, &url)).await?;
        Box::pin(environments::note_address(site, &old)).await?;
        if !site.databases().exists().await? {
            create!(SiteDatabase {
                site: &*site,
                name: &name,
                username: &name,
            })
            .await?;
        }
        Ok(())
    }))
    .await
}

#[cfg(test)]
mod tests {
    use super::{RemovalBegun, Site, removal_refused};

    #[test]
    fn a_setup_refused_by_the_removal_marker_explains_how_to_finish() {
        let failure =
            |message: &str| removal_refused(laravel::Error::msg(format!("Apply site failed (1): Error: {message}")));
        let refused = failure("Site removal in progress");
        assert!(refused.is::<RemovalBegun>());
        assert_eq!(refused.to_string(), Site::FINISH_REMOVAL);
        assert!(!failure("Finish removing site 2 first").is::<RemovalBegun>());
    }
}
