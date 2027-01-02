//! What a panel does first when its database is an older copy. `ops/restore.sh` runs this before a worker starts.
//!
//! In the copy, work is still waiting or running that ended long ago. Going on with it could delete a good
//! backup, put an old password back or buy a second server. So all of it ends here as "not known", and a person
//! looks. Nothing in this file reaches a server or a bucket.

use laravel::crypt::Encrypted;
use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::json;

use super::site_protection::{self, Known};
use super::site_redis;
use crate::models::{
    AccountRescue, ActorType, AuditLog, Backup, BackupRestore, BackupStatus, BuildState, BuildTrouble, Deployment,
    DeploymentStatus, DomainChangeState, Droplet, DropletProblem, DropletState, GitHubDelivery, MoveState, OwedNotice,
    PairProblem, PairState, PanelCopy, PanelCopyPlan, PanelUpdate, PanelUpdateStatus, PasswordChangeState,
    PendingBuild, PhpChangeState, PhpLeftover, ProgramState, RedisChangeState, RestorePurpose, RestoreStatus, Server,
    ServerComposer, ServerDatabase, ServerPair, ServerStatus, ServerTuning, ServerTuningSite, SetupStatus, Site,
    SiteBuild, SiteDomainChange, SiteMove, SitePasswordChange, SitePhpChange, SiteRedisChange, SiteStatus, Team,
    TroubleCode, TunedState, TuningState, VisitorAnswer,
};
use crate::notifications::{Delivery, DeliveryStatus};

/// Why something ended here.
pub const WENT_BACK: &str = "Sokmo went back to an older copy of itself while this was unfinished, so it does not know how it ended. Look at the server before you start it again.";

const BACKUP: &str = "Sokmo went back to an older copy of itself while this was unfinished, so it does not know how it ended. The file can be whole and in the bucket: Sokmo leaves it there.";

/// For the copy itself too: it still ran when it was made.
const PANEL_COPY: &str = "Sokmo came back from an older copy of itself, which was made before this one ended. The file can be whole and in the bucket: Sokmo leaves it there. A new copy starts by itself.";

const OTHER_KEYS: &str = "The keys in /home/sokmo-panel/panel/shared/.env do not open the secrets in this copy. Put APP_KEY, APP_CIPHER and APP_PREVIOUS_KEYS from your recovery file there, in place of the lines that have these names now. Then run the restore again.";

const PASSWORD: &str = "Sokmo went back to an older copy of itself during this change, so it does not know which password the database has. Compare DATABASE_URL in the Environment tab with the .env file on the server.";

/// How many of each kind were unfinished, for the person who restores.
pub type Closed = Vec<(&'static str, u64)>;

/// Ends everything that was unfinished when the copy was made. All of it or nothing, and a second run finds nothing.
pub async fn close_unfinished() -> laravel::Result<Closed> {
    keys_fit().await?;
    db::transaction(async |_| {
        let mut closed = Closed::new();
        Box::pin(backups(&mut closed)).await?;
        Box::pin(site_changes(&mut closed)).await?;
        Box::pin(deploys(&mut closed)).await?;
        Box::pin(sites(&mut closed)).await?;
        Box::pin(servers(&mut closed)).await?;
        Box::pin(panel(&mut closed)).await?;
        closed.retain(|(_, count)| *count > 0);
        Box::pin(note(&closed)).await?;
        Ok(closed)
    })
    .await
}

/// A new server has an app key of its own. With that one the panel starts and looks well, and reaches no server.
/// The next copy of the panel and its recovery file need three of them, which an earlier app key may have locked.
/// Of all others, one that opens is enough: a single damaged one must not stop somebody from coming back.
async fn keys_fit() -> laravel::Result<()> {
    let opens = |(secret,): &(String,)| laravel::crypt::decrypt_string(secret).is_ok();
    let needed = db::query!(
        "SELECT private_key FROM panel_copy_plans
         UNION ALL SELECT keys FROM storage_connections
             WHERE id IN (SELECT storage_connection_id FROM panel_copy_plans)
         UNION ALL SELECT private_key FROM backup_keys
             WHERE team_id = (SELECT min(id) FROM teams) AND EXISTS (SELECT FROM panel_copy_plans)"
    );
    let needed: Vec<(String,)> = needed.select_as().await?;
    let others = db::query!(
        "SELECT private_key FROM backup_keys
         UNION ALL SELECT keys FROM storage_connections
         UNION ALL SELECT token FROM digitalocean_accounts
         UNION ALL SELECT private_key FROM github_apps
         UNION ALL SELECT secrets FROM notification_channels
         UNION ALL SELECT ssh_private_key FROM servers WHERE ssh_private_key IS NOT NULL
         UNION ALL SELECT agent_private_key FROM servers WHERE agent_private_key IS NOT NULL
         UNION ALL SELECT url FROM panel_heartbeats WHERE url IS NOT NULL
         UNION ALL SELECT two_factor_secret FROM users WHERE two_factor_secret IS NOT NULL"
    );
    let others: Vec<(String,)> = others.select_as().await?;
    if !needed.iter().all(opens) || !(others.is_empty() || others.iter().any(opens)) {
        return Err(laravel::Error::msg(OTHER_KEYS));
    }
    Ok(())
}

async fn backups(closed: &mut Closed) -> laravel::Result<()> {
    // The file stays: it can be the good one that the panel counted later.
    let ended = update!(Backup::known().filter(Backup::status.is_in(BackupStatus::ACTIVE)) {
        status: BackupStatus::Failed,
        error: Some(BACKUP),
        upload_open: false,
        upload_id: None::<String>,
        clean_up_at: None::<Timestamp>,
        finished_at: laravel::now(),
    })
    .await?;
    closed.push(("backups", ended));
    // Not counted: the copy that came back is one of these, and nobody has to look at a server for it.
    update!(PanelCopy::query().filter(PanelCopy::status.is_in(BackupStatus::ACTIVE)) {
        status: BackupStatus::Failed,
        error: Some(PANEL_COPY),
        upload_open: false,
        upload_id: None::<String>,
        clean_up_at: None::<Timestamp>,
        finished_at: laravel::now(),
    })
    .await?;
    update!(PanelCopyPlan::query().filter(PanelCopyPlan::storage_connection_id.is_not_null()) {
        next_run_at: laravel::now(),
    })
    .await?;

    let moving = || BackupRestore::query().filter(BackupRestore::status.is_in(RestoreStatus::MOVING));
    let tests = update!(moving().filter(BackupRestore::purpose.ne(RestorePurpose::Keep)) {
        status: RestoreStatus::NotRun,
        error: Some(WENT_BACK),
        job_id: None::<Uuid>,
        finished_at: laravel::now(),
    })
    .await?;
    let restores = update!(moving() {
        status: RestoreStatus::Failed,
        error: Some(WENT_BACK),
        job_id: None::<Uuid>,
        finished_at: laravel::now(),
    })
    .await?;
    closed.push(("restores", tests + restores));
    Ok(())
}

/// The changes that hold a site while they run. They let it go here, without a word at the site itself.
async fn site_changes(closed: &mut Closed) -> laravel::Result<()> {
    let ended = update!(SiteMove::query().filter(SiteMove::state.eq(MoveState::Open)) {
        state: MoveState::CalledOff,
        reason: Some(WENT_BACK),
        finished_at: laravel::now(),
    })
    .await?;
    closed.push(("site moves", ended));

    let let_go = db::query!(
        "UPDATE sites SET environment_pending_at = NULL, environment_claimed = false
         WHERE id IN (SELECT site_id FROM site_password_changes WHERE finished_at IS NULL AND holds_site)
            OR id IN (SELECT site_id FROM server_tuning_sites WHERE finished_at IS NULL AND holds_site)"
    );
    let_go.update().await?;
    let ended = update!(SitePasswordChange::query().filter(SitePasswordChange::finished_at.is_null()) {
        state: PasswordChangeState::Kept,
        error: Some(PASSWORD),
        password: None::<String>,
        holds_site: false,
        claim_id: None::<Uuid>,
        finished_at: laravel::now(),
    })
    .await?;
    closed.push(("database password changes", ended));
    // Also those that had ended: somebody heard it long ago.
    update!(SitePasswordChange::query().filter(SitePasswordChange::to_tell.eq(true)) { to_tell: false }).await?;

    update!(ServerTuningSite::query().filter(ServerTuningSite::finished_at.is_null()) {
        state: TunedState::Left,
        reason: Some(WENT_BACK),
        holds_site: false,
        finished_at: laravel::now(),
    })
    .await?;
    let ended = update!(ServerTuning::query().filter(ServerTuning::finished_at.is_null()) {
        state: TuningState::Stopped,
        error: Some(WENT_BACK),
        claim_id: None::<Uuid>,
        finished_at: laravel::now(),
    })
    .await?;
    closed.push(("tunings of a server", ended));
    update!(ServerTuningSite::query().filter(ServerTuningSite::to_tell.eq(true)) { to_tell: false }).await?;

    let ended = update!(SiteDomainChange::query()
        .filter(SiteDomainChange::state.is_not_in(DomainChangeState::ENDED)) {
        state: DomainChangeState::Failed,
        error: Some(WENT_BACK),
    })
    .await?;
    closed.push(("domain changes", ended));

    let ended = update!(SitePhpChange::query().filter(SitePhpChange::busy()) {
        state: PhpChangeState::Failed,
        error: Some(WENT_BACK),
        job_id: None::<Uuid>,
        finished_at: laravel::now(),
    })
    .await?;
    let kept = update!(SitePhpChange::query().filter(SitePhpChange::leftover.is_in(PhpLeftover::MOVING)) {
        leftover: Some(PhpLeftover::Kept),
        removal_error: Some(WENT_BACK),
        removal_job_id: None::<Uuid>,
    })
    .await?;
    // A newer removal has no finish time. Forget its job without offering the version for removal.
    let sent = SitePhpChange::removal_job_id.is_not_null() | SitePhpChange::removal_sent_at.is_not_null();
    let unknown = update!(SitePhpChange::query().filter(!SitePhpChange::known_leftover() & sent) {
        removal_job_id: None::<Uuid>,
        removal_sent_at: None::<Timestamp>,
        removal_error: Some(WENT_BACK),
    })
    .await?;
    closed.push(("PHP changes", ended + kept + unknown));

    site_redis::note_all().await?;
    let ended = update!(SiteRedisChange::open() {
        state: RedisChangeState::Failed,
        error: Some(WENT_BACK),
        before: None::<Encrypted<String>>,
        finished_at: laravel::now(),
    })
    .await?;
    closed.push(("Redis changes", ended));
    Ok(())
}

async fn deploys(closed: &mut Closed) -> laravel::Result<()> {
    let trouble = BuildTrouble {
        code: TroubleCode::Interrupted,
        text: WENT_BACK.to_owned(),
        missing: Vec::new(),
        needed_mib: None,
        free_mib: None,
        said: None,
    };
    update!(SiteBuild::known_open() {
        state: BuildState::Failed,
        problem: Some(Json(trouble)),
        job_id: None::<Uuid>,
        finished_at: laravel::now(),
    })
    .await?;
    // Which release runs is what the server says.
    let running = Deployment::query()
        .filter(Deployment::status.eq(DeploymentStatus::Running))
        .select_column(Deployment::site_id);
    let running = Site::query().filter(Site::id.is_in(running));
    update!(running.clone() {
        current_release_id: None::<u64>
    })
    .await?;
    update!(running.filter(Site::status.is_in(SiteStatus::SAVED)) {
        status: SiteStatus::Down
    })
    .await?;
    let steps = db::query!(
        "UPDATE deployment_steps SET output = output || {WENT_BACK} || E'\n', status = 'failed', finished_at = now()
         WHERE status = 'running' AND deployment_id IN (SELECT id FROM deployments WHERE status IN ('queued', 'running'))"
    );
    steps.update().await?;
    let steps = db::query!(
        "UPDATE deployment_steps SET status = 'skipped'
         WHERE status = 'pending' AND deployment_id IN (SELECT id FROM deployments WHERE status IN ('queued', 'running'))"
    );
    steps.update().await?;
    let ended = update!(Deployment::query()
        .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running])) {
        status: DeploymentStatus::Failed,
        finished_at: laravel::now(),
    })
    .await?;
    update!(Deployment::query().filter(Deployment::told_at.is_null()) { told_at: laravel::now() }).await?;
    let builds = update!(GitHubDelivery::query().filter(GitHubDelivery::pending_build.is_not_null()) {
        pending_build: None::<PendingBuild>,
    })
    .await?;
    let pushes = update!(Site::query().filter(Site::next_push.is_not_null()) {
        next_push: None::<Json<crate::models::NextPush>>,
    })
    .await?;
    closed.push(("deploys", ended + builds + pushes));
    // Of the builds that the panel does not know, the newest can be one that somebody rolled back.
    // And of the releases, the newest can be one that the panel does not know, see `CheckLiveRelease`.
    update!(Site::query() {
        builds_since: laravel::now(),
        restored_at: laravel::now(),
    })
    .await?;
    Ok(())
}

async fn sites(closed: &mut Closed) -> laravel::Result<()> {
    let waiting =
        Site::setup_status.is_in([SetupStatus::Pending, SetupStatus::Running]) | Site::setup_waiting_at.is_not_null();
    let known = Site::setup_status.is_in(SetupStatus::KNOWN);
    let ended = update!(Site::query().filter(waiting & known) {
        setup_status: SetupStatus::Failed,
        setup_started_at: None::<Timestamp>,
        setup_waiting_at: None::<Timestamp>,
        setup_error: Some(WENT_BACK),
        setup_error_code: None::<String>,
    })
    .await?;
    closed.push(("site setups", ended));
    update!(Site::query().filter(Site::setup_status.eq(SetupStatus::Failed)) { setup_held: true }).await?;
    let ended = update!(Site::query().filter(Site::environment_pending_at.is_not_null()) {
        environment_pending_at: None::<Timestamp>,
        environment_claimed: false,
        environment_error: Some(WENT_BACK),
    })
    .await?;
    closed.push(("environment changes", ended));
    // The write that a person agreed to may have gone out after the copy, and a question of before is no longer the same.
    update!(Site::query() {
        app_key_replaces: None::<String>,
        app_key_revision: Some(laravel::str::uuid()),
    })
    .await?;
    let ended = update!(Site::query().filter(Site::removing_at.is_not_null()) {
        removing_at: None::<Timestamp>,
        removal_id: None::<Uuid>,
        removal_claimed: false,
        removal_error: Some(WENT_BACK),
    })
    .await?;
    closed.push(("removals of a site", ended));
    let ended = update!(Site::query().filter(Site::database_revoking_at.is_not_null()) {
        database_revoking_at: None::<Timestamp>,
    })
    .await?;
    closed.push(("closings of a database's access", ended));

    let ended = update!(Site::query().filter(Site::ssh_keys_synced_version.lt(Site::ssh_keys_version)) {
        ssh_keys_error: Some(WENT_BACK),
    })
    .await?;
    closed.push(("changes of SSH access", ended));
    // A server ignores a list with a lower number than its last one, so a key that somebody removes from now on
    // needs a number that no list had before.
    let number = laravel::now().timestamp().as_second();
    update!(Site::query() {
        ssh_keys_version: number,
        ssh_keys_synced_version: number,
    })
    .await?;

    closed.push(("changes of a site's protection", Box::pin(protection()).await?));
    let ended = update!(VisitorAnswer::query().filter(VisitorAnswer::applied_at.is_null()) {
        applied_at: laravel::now(),
    })
    .await?;
    closed.push(("answers for visitors", ended));
    Ok(())
}

/// The next visit of a server brings what is not in step, and so does a deploy or a setup. The server can have
/// newer settings than the copy, also Off, so all of them hold it until a person saves.
async fn protection() -> laravel::Result<u64> {
    let sites = Site::query()
        .filter(Site::protection_since.is_not_null())
        .with(Site::server)
        .get()
        .await?;
    let mut known = Known::of(sites.iter().map(|site| site.id).collect()).await?;
    let mut changed = 0;
    for mut site in sites {
        let known = known.remove(&site.id).unwrap_or_default();
        let wanted = site_protection::wanted(&site, &site.server, &known);
        if site_protection::in_step(&site, &wanted) {
            continue;
        }
        update!(site {
            protection_sent: Some(Json(Box::new(wanted))),
            protection_unsure: false,
        })
        .await?;
        changed += 1;
    }
    update!(Site::query().filter(Site::protection_since.is_not_null()) { protection_held: true }).await?;
    Ok(changed)
}

async fn servers(closed: &mut Closed) -> laravel::Result<()> {
    // Without its keys: one of them may be damaged.
    let own = db::query!("SELECT host_key FROM servers WHERE runs_panel FOR UPDATE");
    let own: Vec<(Option<String>,)> = own.select_as().await?;
    if let [(saved,)] = own.as_slice() {
        let local = laravel::resolve::<crate::services::local_server::LocalServer>().await?;
        if saved.is_none() || local.host_key().await != *saved {
            db::query!("UPDATE servers SET runs_panel = false, allow_new_sites = true WHERE runs_panel")
                .update()
                .await?;
        }
    }
    let steps = db::query!(
        "UPDATE provision_steps SET output = output || {WENT_BACK} || E'\n', status = 'failed' WHERE status = 'running'
            AND server_id IN (SELECT id FROM servers WHERE status IN ('waiting', 'provisioning', 'ready', 'failed')
                AND role IN ('app', 'app_database', 'database') AND web_server IN ('caddy', 'nginx'))"
    );
    steps.update().await?;
    let setups = update!(Server::query().filter(Server::with_status(ServerStatus::Provisioning)) {
        status: ServerStatus::Failed,
        provision_started_at: None::<Timestamp>,
        provision_error: Some(WENT_BACK),
    })
    .await?;
    closed.push(("server setups", setups));
    let switches = update!(Server::query().filter(Server::known_names() & Server::switching_agent.eq(true)) {
        switching_agent: false,
        agent_switch_started_at: None::<Timestamp>,
        agent_error: Some(WENT_BACK),
    })
    .await?;
    closed.push(("agent switches", switches));
    update!(Server::query().filter(Server::known_names() & Server::maintenance_id.is_not_null()) {
        maintenance_id: None::<Uuid>,
        maintenance_claimed: false,
    })
    .await?;

    // A new try looks for the droplet first, so nobody pays for a second one.
    let ended = update!(Droplet::query().filter(Droplet::state.is_in(DropletState::LIVE)) {
        state: DropletState::Failed,
        problem: Some(DropletProblem::Unanswered),
        maybe_created: true,
        claimed_until: None::<Timestamp>,
    })
    .await?;
    closed.push(("new droplets", ended));
    let ended = update!(ServerPair::query().filter(ServerPair::state.is_in(PairState::OPEN)) {
        state: PairState::Failed,
        problem: Some(PairProblem::Server),
        detail: Some(WENT_BACK),
        claimed_until: None::<Timestamp>,
    })
    .await?;
    // The way that a pair was opening can be the one it uses now.
    db::query!("UPDATE server_pairs SET opening = NULL WHERE opening IS NOT NULL")
        .update()
        .await?;
    closed.push(("connections of two servers", ended));
    let ended = update!(ServerDatabase::query().filter(ServerDatabase::state.eq(ProgramState::Installing)) {
        state: ProgramState::Unclear,
        error: Some(WENT_BACK),
    })
    .await?;
    closed.push(("database installations", ended));
    let ended = update!(ServerComposer::query().filter(ServerComposer::changing.is_not_null()) {
        changing: None::<String>,
        wanted: None::<String>,
        job_id: None::<Uuid>,
        sent_at: None::<Timestamp>,
        silent_since: None::<Timestamp>,
        error: Some(WENT_BACK),
    })
    .await?;
    closed.push(("Composer changes", ended));
    Ok(())
}

async fn panel(closed: &mut Closed) -> laravel::Result<()> {
    let ended = update!(PanelUpdate::query().filter(PanelUpdate::status.is_in(PanelUpdateStatus::ACTIVE)) {
        status: PanelUpdateStatus::Failed,
        error: Some("Sokmo went back to an older copy of itself, which was made during this update."),
        finished_at: laravel::now(),
    })
    .await?;
    closed.push(("updates of the panel", ended));
    let unsent = [DeliveryStatus::Pending, DeliveryStatus::Retrying, DeliveryStatus::Held];
    let ended = update!(Delivery::query().filter(Delivery::status.is_in(unsent)) {
        status: DeliveryStatus::Failed,
        error: Some("Sokmo went back to an older copy of itself before this was sent. It can have gone out already."),
    })
    .await?;
    let owed = OwedNotice::query().delete().await?;
    // The services that did not come back after an update of a server.
    let heard = db::query!(
        "UPDATE server_changes SET told_at = coalesce(told_at, now()), told_services =
             (SELECT coalesce(jsonb_agg(service->'unit'), '[]') FROM jsonb_array_elements(services) service)"
    );
    heard.update().await?;
    closed.push(("messages", ended + owed));
    // A link that was used after the copy was made would work a second time.
    let ended = AccountRescue::query().delete().await?;
    closed.push(("links for a new password", ended));
    // Nothing runs, so nobody holds a lock or needs a job.
    db::table("jobs").delete().await?;
    db::table("cache_locks").delete().await?;
    Ok(())
}

/// One line in the Diary of the panel's first team, like that of an update.
async fn note(closed: &Closed) -> laravel::Result<()> {
    let Some(team_id) = Team::query().order_by(Team::id).value(Team::id).await? else {
        return Ok(());
    };
    let count: u64 = closed.iter().map(|(_, count)| count).sum();
    create!(AuditLog {
        team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "panel.restored",
        target: "an older copy of itself",
        result: "succeeded",
        meta: (count > 0).then(|| {
            let unfinished = "that was unfinished in it does not go on. Each place says so itself.";
            json!({ "reason": format!("Work {unfinished}") })
        }),
    })
    .await?;
    Ok(())
}
