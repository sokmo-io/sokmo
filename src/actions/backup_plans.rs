//! The schedule of a site's backups: turning it on, starting what is due, and telling the team when
//! backups stop working. See `docs/decisions/0025-backups.md`.

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde_json::json;

use super::status_report::array;
use super::{backups, restore_tests, storage};
use crate::models::{
    ActorType, AuditLog, Backup, BackupDefault, BackupEvery, BackupKey, BackupPlan, BackupStatus, BackupTrigger,
    Runtime, Server, Site, SiteDatabase, StopCause, StorageConnection, Team, User, newest_of,
};
use crate::notifications::{FailedBackups, backups_failed, backups_missing, backups_recovered, notify};
use crate::support::counted;

/// No good backup for so long is worth a message, whatever the reason.
pub const MISSING_AFTER_DAYS: i64 = 2;

/// A good backup that began so shortly before a run counts for it. Its data is as old as its beginning.
const COUNTS_MINUTES: i64 = 60;

/// Sites of one team that fail within an hour share a message: twenty on one server would
/// otherwise send twenty.
pub(super) const TOLD_EVERY_MINUTES: i64 = 60;

/// What a person chose, for one or many sites.
pub struct Choice {
    pub every: BackupEvery,
    pub keep_days: i16,
    /// Not needed to turn a schedule off.
    pub storage: Option<Uuid>,
    /// Whether sites that get a database later get this plan by themselves. `None` leaves that as it is.
    pub new_sites: Option<bool>,
}

pub struct Changed {
    /// The domains of the sites whose plan is different now.
    pub sites: Vec<String>,
    /// How many of the chosen sites have no database.
    pub without_database: u64,
    /// The servers that kept chosen sites from getting a plan, because they are not on the Sokmo
    /// agent, and how many sites that were.
    pub servers: Vec<String>,
    pub on_old_servers: u64,
    /// How many sites make their first copy now.
    pub first: u64,
}

/// Gives sites of the person's team a schedule, changes it, or turns it off. `zone` is the person's
/// time zone; a plan that is already on keeps the one it has.
pub async fn configure(
    user: &User,
    mut ids: Vec<Uuid>,
    choice: &Choice,
    zone: &str,
    may_shorten: &(dyn Fn() -> laravel::Result<()> + Sync),
) -> laravel::Result<Changed> {
    ids.sort_unstable();
    ids.dedup();
    let on = choice.every != BackupEvery::Off;
    let (changed, first) = db::transaction(async |_| {
        let team_id = user.current_team_id;
        let known = Site::for_work()
            .filter(Site::team_id.eq(team_id) & Site::public_id.is_in(&ids))
            .pluck(Site::id)
            .await?;
        let sites = backups::lock_for_backup(&known).await?;
        if sites.len() != ids.len() {
            return Err(laravel::abort(404));
        }
        let storage = match choice.storage {
            Some(storage) => {
                StorageConnection::query()
                    .filter(StorageConnection::public_id.eq(storage) & StorageConnection::team_id.eq(team_id))
                    .lock_for_update()
                    .first()
                    .await?
            }
            None => None,
        };
        if on && storage.is_none() {
            invalid!(storage => "Choose one of this team's storage connections.");
        }
        if on && let Some(storage) = &storage {
            storage::check_for_backups(storage).await?;
        }
        let key = if on { backups::saved_key(team_id).await? } else { None };
        if on && key.is_none() {
            invalid!(plan => "The owner must download the backup key first. Without it, nobody can open a backup.");
        }

        let site_ids: Vec<u64> = sites.iter().map(|site| site.id).collect();
        super::site_move::check_sites(&site_ids, "plan").await?;
        let with_database = SiteDatabase::query()
            .filter(SiteDatabase::site_id.is_in(&site_ids))
            .pluck(SiteDatabase::site_id)
            .await?;
        let mut plans = BackupPlan::query()
            .filter(BackupPlan::site_id.is_in(&site_ids))
            .order_by(BackupPlan::id)
            .lock_for_update()
            .get()
            .await?;
        let storage_connection_id = storage.as_ref().map(|storage| storage.id);
        let now = laravel::now().timestamp();
        let mut changed = Changed {
            sites: Vec::new(),
            without_database: 0,
            servers: Vec::new(),
            on_old_servers: 0,
            first: 0,
        };
        let mut begins = Vec::new();
        let old_servers = if on { not_on_agent(team_id).await? } else { Vec::new() };
        for site in sites.iter().filter(|site| !site.removing()) {
            let plan = plans.iter_mut().find(|plan| plan.site_id == site.id);
            if on && !with_database.contains(&site.id) {
                changed.without_database += 1;
                continue;
            }
            let was = plan.as_ref().map_or(BackupEvery::Off, |plan| plan.every);
            if !on {
                if let Some(plan) = plan.filter(|_| was != BackupEvery::Off) {
                    update!(plan {
                        every: BackupEvery::Off,
                        next_run_at: None::<Timestamp>,
                        next_test_at: None::<Timestamp>,
                    })
                    .await?;
                    changed.sites.push(site.domain.clone());
                }
                continue;
            }
            if let Some(server) = old_servers
                .iter()
                .find(|server| server.id == backups::database_server(site))
            {
                changed.on_old_servers += 1;
                if !changed.servers.contains(&server.name) {
                    changed.servers.push(server.name.clone());
                }
                continue;
            }
            let turned_on = was == BackupEvery::Off;
            let zone = match &plan {
                Some(plan) if !turned_on => plan.time_zone.clone(),
                _ => zone.to_owned(),
            };
            let next_run_at = BackupPlan::next_run(choice.every, &zone, site.public_id, now)?;
            let next_test_at = Some(BackupPlan::next_test(&zone, site.public_id, now)?);
            if turned_on {
                begins.push(site);
            }
            let Some(plan) = plan else {
                create!(BackupPlan {
                    team_id,
                    site_id: site.id,
                    storage_connection_id,
                    every: choice.every,
                    keep_days: choice.keep_days,
                    time_zone: zone,
                    next_run_at,
                    next_test_at,
                    turned_on_at: Some(now),
                    turned_on_by: Some(user.name.as_str()),
                })
                .await?;
                changed.sites.push(site.domain.clone());
                continue;
            };
            if plan.keep_days > choice.keep_days {
                may_shorten()?;
            }
            if turned_on {
                // A fresh start: what went wrong before it was off is not news any more.
                update!(plan {
                    time_zone: zone,
                    turned_on_at: Some(now),
                    turned_on_by: Some(user.name.as_str()),
                    failing_since: None::<Timestamp>,
                    failed_told_at: None::<Timestamp>,
                    missing_told_at: None::<Timestamp>,
                    recovered_told_at: None::<Timestamp>,
                    next_test_at,
                    test_failing_since: None::<Timestamp>,
                    test_failed_told_at: None::<Timestamp>,
                    test_recovered_told_at: None::<Timestamp>,
                })
                .await?;
            } else if was == choice.every
                && plan.keep_days == choice.keep_days
                && plan.storage_connection_id == storage_connection_id
            {
                continue;
            }
            if was != choice.every {
                update!(plan {
                    every: choice.every,
                    next_run_at
                })
                .await?;
            }
            update!(plan {
                keep_days: choice.keep_days,
                storage_connection_id
            })
            .await?;
            changed.sites.push(site.domain.clone());
        }
        // Nothing would run, and only the page of the server can change that.
        if on && changed.on_old_servers == sites.len() as u64 && changed.on_old_servers > 0 {
            invalid!(plan => needs_agent(&changed.servers));
        }
        if !on {
            stop_waiting(&site_ids).await?;
            restore_tests::stop_waiting(&site_ids).await?;
        }
        if let Some(new_sites) = choice.new_sites {
            plan_later(user, choice, storage_connection_id, zone, on && new_sites).await?;
        }
        record(user, choice, &changed.sites).await?;
        let first = match (key, storage_connection_id) {
            (Some(key), Some(connection_id)) => Box::pin(first_copies(&begins, connection_id, &key)).await?,
            _ => Vec::new(),
        };
        changed.first = first.len() as u64;
        Ok((changed, first))
    })
    .await?;
    Box::pin(backups::begin(&first)).await;
    Ok(changed)
}

/// Puts the first copy of sites in line whose schedule was just turned on, so that nobody waits for the
/// night to hear whether it works. A copy that is on its way to the same place counts, and so does a good
/// one from a moment ago. Call it with the sites and their plans locked. Returns the servers that have a
/// copy to make or open.
async fn first_copies(sites: &[&Site], connection_id: u64, key: &BackupKey) -> laravel::Result<Vec<u64>> {
    if sites.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<u64> = sites.iter().map(|site| site.id).collect();
    let listed = array(&ids);
    // That was the first one of a schedule before this one.
    update!(Backup::known().filter(db::raw!("site_id = ANY({listed}::bigint[]) AND first")) {
        first: false
    })
    .await?;
    let recent = laravel::now().minus(COUNTS_MINUTES.minutes()).timestamp();
    let good = Backup::status.eq(BackupStatus::Succeeded) & Backup::started_at.ge(recent);
    // Locked, so that nobody deletes one that counts. One that is being deleted is not found.
    let found = Backup::query()
        .filter(Backup::site_id.is_in(&ids))
        .filter(Backup::status.is_in(BackupStatus::ACTIVE) | good | Backup::unknown_work())
        .order_by(Backup::id.desc())
        .lock_for_update()
        .get()
        .await?;
    let mut servers = Vec::new();
    for site in sites {
        let server = backups::database_server(site);
        let of_site = || found.iter().filter(|backup| backup.site_id == Some(site.id));
        if of_site().any(|backup| backup.finished_at.is_none() && backup.known_status() == BackupStatus::Unknown) {
            continue;
        }
        let on_its_way = of_site().find(|backup| backup.status.active());
        if on_its_way.is_some_and(|backup| !counts_for(backup, site, Some(connection_id))) {
            // A site has one backup at a time: the first one follows with [`make_room_for_first`].
            continue;
        }
        let counts = on_its_way.or_else(|| of_site().find(|backup| counts_for(backup, site, Some(connection_id))));
        match counts {
            Some(backup) => {
                let mut backup = backup.clone();
                update!(backup { first: true }).await?;
                if backup.status == BackupStatus::Succeeded {
                    restore_tests::after_first(site, &backup).await?;
                }
            }
            None => drop(backups::enqueue_scheduled(site, connection_id, key, true).await?),
        }
        if !servers.contains(&server) {
            servers.push(server);
        }
    }
    Ok(servers)
}

/// Whether this backup holds what the schedule copies, in the `place` where it goes.
pub(super) fn counts_for(backup: &Backup, site: &Site, place: Option<u64>) -> bool {
    backup.known_status() != BackupStatus::Unknown
        && place.is_some()
        && backup.storage_connection_id == place
        && backup.database_kind == site.database_kind
}

/// The storage connection where the schedule of this site sends its backups, while it is on.
pub(super) async fn place_of(site_id: u64) -> laravel::Result<Option<u64>> {
    let plan = BackupPlan::first_where(BackupPlan::site_id.eq(site_id)).await?;
    Ok(plan
        .filter(|plan| plan.every != BackupEvery::Off)
        .and_then(|plan| plan.storage_connection_id))
}

/// Puts the first copy in line once a backup ended that did not count for the schedule: it was on its way
/// to another place when that was turned on, or the schedule goes to another place since. Call it with the
/// site locked.
pub(super) async fn make_room_for_first(site: &Site, ended: &Backup) -> laravel::Result<()> {
    let not_wanted = ended.first && ended.stopping == Some(StopCause::Person);
    if not_wanted {
        return Ok(());
    }
    let place = place_of(site.id).await?;
    let Some(connection_id) = place.filter(|_| !counts_for(ended, site, place)) else {
        return Ok(());
    };
    // One that a deploy stopped is in line again, and goes first.
    let another = Backup::busy_on(site).exists().await?;
    if !another
        && Box::pin(waits_for_first(site)).await?
        && let Some(key) = backups::saved_key(site.team_id).await?
    {
        backups::enqueue_scheduled(site, connection_id, &key, true).await?;
    }
    Ok(())
}

/// [`counts_for`] for the first try of this second one. One from before that was saved counts too, so that no
/// failure goes unsaid.
fn first_try_counts_for(second: &Backup, site: &Site, place: Option<u64>) -> bool {
    second.first_try.as_ref().is_none_or(|Json(first_try)| {
        first_try.storage_connection_id == place && first_try.database_kind == site.database_kind
    })
}

/// Puts the second try of the schedule in line again after a person's backup that took its turn, when only one of
/// the two went where the schedule goes: that one failed, and is the first try there. Call it with the site locked,
/// before [`make_room_for_first`]: the first copy has two tries too.
pub(super) async fn try_again_at_home(site: &Site, ended: &Backup) -> laravel::Result<()> {
    if ended.trigger != BackupTrigger::Manual || ended.attempt != 2 {
        return Ok(());
    }
    let place = place_of(site.id).await?;
    let Some(connection_id) = place else {
        return Ok(());
    };
    let first_there = first_try_counts_for(ended, site, place);
    let (first_try, worked_before) = match (first_there, counts_for(ended, site, place)) {
        (true, false) => (ended.first_try.clone(), ended.worked_before),
        // The schedule went after it, and this was the first failure over there.
        (false, true) if ended.status == BackupStatus::Failed => (
            Some(Json(backups::first_try(ended))),
            i32::try_from(ended.worked()).unwrap_or(i32::MAX),
        ),
        _ => return Ok(()),
    };
    // One that a deploy stopped is in line again, and goes first. And a schedule that was turned on since then
    // has made its own beginning.
    let another = Backup::busy_on(site).exists().await?;
    if !another
        && !called_off(site.id, ended.created_at, ended.first).await?
        && let Some(key) = backups::saved_key(site.team_id).await?
    {
        let first = Box::pin(waits_for_first(site)).await?;
        let mut again = backups::enqueue_scheduled(site, connection_id, &key, first).await?;
        update!(again {
            attempt: 2,
            first_try,
            start_after: Some(backups::second_try_at()),
            worked_before,
        })
        .await?;
    }
    Ok(())
}

/// Whether the next good backup of this site is the first one of its schedule: since that was turned on, or
/// since it goes to another place. One from before backups were marked counts too. Call it with the site
/// locked.
pub(super) async fn waits_for_first(site: &Site) -> laravel::Result<bool> {
    let site_id = i64::try_from(site.id)?;
    let kind = site.database_kind.as_str();
    let waits = db::query!(
        "SELECT EXISTS (
            SELECT FROM backup_plans plans WHERE site_id = {site_id} AND every <> 'off' AND turned_on_at IS NOT NULL
                AND NOT EXISTS (
                    SELECT FROM backups WHERE backups.site_id = plans.site_id AND status = 'succeeded' AND kind = 'database'
                        AND (first OR created_at >= plans.turned_on_at) AND database_kind = {kind}
                        AND storage_connection_id IS NOT DISTINCT FROM plans.storage_connection_id
                )
        )"
    )
    .scalar::<bool>()
    .await?;
    Ok(waits.unwrap_or_default())
}

/// The team's servers that Sokmo still reaches as root. No backup runs there.
async fn not_on_agent(team_id: u64) -> laravel::Result<Vec<Server>> {
    let servers = Server::query().filter(Server::team_id.eq(team_id)).get().await?;
    Ok(servers.into_iter().filter(|server| !server.on_agent()).collect())
}

/// What to do about servers that are not on the agent, as the page and the errors say it.
pub fn needs_agent(servers: &[String]) -> String {
    match servers {
        [server] => format!("Backups need the Sokmo agent on {server}. Switch it on its server page first."),
        _ => format!(
            "Backups need the Sokmo agent on {}. Switch them on their server pages first.",
            servers.join(", ")
        ),
    }
}

/// Saves what new sites get, or that they get nothing.
async fn plan_later(
    user: &User,
    choice: &Choice,
    storage_connection_id: Option<u64>,
    zone: &str,
    on: bool,
) -> laravel::Result<()> {
    let team_id = user.current_team_id;
    // The team's row is the lock: there may be no default to lock yet.
    Team::query()
        .filter(Team::id.eq(team_id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    let old = BackupDefault::first_where(BackupDefault::team_id.eq(team_id)).await?;
    let same = old.as_ref().is_some_and(|old| {
        old.every == choice.every
            && old.keep_days == choice.keep_days
            && old.storage_connection_id == storage_connection_id
    });
    if on == old.is_some() && (same || !on) {
        return Ok(());
    }
    let meta = json!({ "every": if on { choice.every } else { BackupEvery::Off }, "keep_days": choice.keep_days });
    match old {
        Some(old) if !on => old.delete().await?,
        Some(mut old) => {
            update!(old {
                every: choice.every,
                keep_days: choice.keep_days,
                storage_connection_id
            })
            .await?;
        }
        None => {
            create!(BackupDefault {
                team_id,
                storage_connection_id,
                every: choice.every,
                keep_days: choice.keep_days,
                time_zone: zone,
                chosen_by: &user.name,
            })
            .await?;
        }
    }
    AuditLog::user(user, "backup.plan", "new sites", "succeeded", Some(meta)).await?;
    Ok(())
}

/// Gives sites that got their database after the team chose a plan for new ones that plan. A site
/// that ever had a plan keeps its own, also when it is off.
async fn plan_new_sites() -> laravel::Result<()> {
    let agent = sokmo_engine::agent::USER;
    let runtimes = serde_json::to_value(Runtime::KNOWN)?;
    let new: Vec<(i64,)> = db::query!(
        "SELECT sites.id FROM backup_defaults defaults
         JOIN sites ON sites.team_id = defaults.team_id AND sites.removing_at IS NULL AND sites.setup_status = 'ok'
         JOIN site_databases ON site_databases.site_id = sites.id AND site_databases.created_at > defaults.created_at
         JOIN servers ON servers.id = COALESCE(sites.database_server_id, sites.server_id) AND servers.ssh_user = {agent}
            AND servers.status IN ('waiting', 'provisioning', 'ready', 'failed')
            AND servers.role IN ('app', 'app_database', 'database') AND servers.web_server IN ('caddy', 'nginx')
         WHERE defaults.storage_connection_id IS NOT NULL AND sites.database_kind IN ('postgresql', 'mysql', 'mariadb')
            AND jsonb_exists({runtimes}::jsonb, sites.runtime)
            AND NOT EXISTS (SELECT 1 FROM backup_plans WHERE backup_plans.site_id = sites.id)
         ORDER BY sites.id"
    )
    .select_as()
    .await?;
    for (site_id,) in new {
        // As below: one site's trouble must not keep the others waiting.
        if let Err(error) = Box::pin(plan_new_site(u64::try_from(site_id)?)).await {
            tracing::error!(site_id, %error, "could not plan the backups of a new site");
        }
    }
    Ok(())
}

async fn plan_new_site(site_id: u64) -> laravel::Result<()> {
    let first = db::transaction(async |_| {
        // The lock that `configure` and a second scheduler wait for.
        let Some(site) = backups::lock_for_schedule(site_id).await? else {
            return Ok(Vec::new());
        };
        let default = async || BackupDefault::first_where(BackupDefault::team_id.eq(site.team_id)).await;
        let Some(storage_id) = default().await?.and_then(|default| default.storage_connection_id) else {
            return Ok(Vec::new());
        };
        // In the order of whoever chooses storage for backups. Only then the choice stays as it is.
        StorageConnection::query()
            .filter(StorageConnection::id.eq(storage_id))
            .lock_for_update()
            .first()
            .await?;
        storage::decide(site.team_id).await?;
        let default = default()
            .await?
            .filter(|default| default.storage_connection_id == Some(storage_id));
        let planned = BackupPlan::query()
            .filter(BackupPlan::site_id.eq(site.id))
            .exists()
            .await?;
        let (Some(default), false) = (default, planned) else {
            return Ok(Vec::new());
        };
        let now = laravel::now().timestamp();
        create!(BackupPlan {
            team_id: site.team_id,
            site_id: site.id,
            storage_connection_id: default.storage_connection_id,
            every: default.every,
            keep_days: default.keep_days,
            time_zone: &default.time_zone,
            next_run_at: BackupPlan::next_run(default.every, &default.time_zone, site.public_id, now)?,
            next_test_at: Some(BackupPlan::next_test(&default.time_zone, site.public_id, now)?),
            turned_on_at: Some(now),
            turned_on_by: Some(default.chosen_by.as_str()),
        })
        .await?;
        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "backup.plan",
            target: &site.domain,
            result: "succeeded",
            meta: Some(json!({ "every": default.every, "keep_days": default.keep_days })),
        })
        .await?;
        match (backups::saved_key(site.team_id).await?, default.storage_connection_id) {
            (Some(key), Some(connection_id)) => Box::pin(first_copies(&[&site], connection_id, &key)).await,
            _ => Ok(Vec::new()),
        }
    })
    .await?;
    Box::pin(backups::begin(&first)).await;
    Ok(())
}

/// Why a backup or a weekly test of the schedule did not start.
pub(super) const TURNED_OFF: &str = "The schedule was turned off.";

/// Whether the schedule that put something in line at `queued_at` was turned off since. Turned on again,
/// it is a new one, and only what belongs to its `first` copy is still wanted: it took that over. Call it
/// with the site locked, as turning it off does.
pub(super) async fn called_off(site_id: u64, queued_at: Timestamp, first: bool) -> laravel::Result<bool> {
    let plan = BackupPlan::first_where(BackupPlan::site_id.eq(site_id)).await?;
    let wanted = plan
        .filter(|plan| plan.every != BackupEvery::Off)
        .is_some_and(|plan| belongs_to(&plan, queued_at, first));
    Ok(!wanted)
}

/// Whether the schedule of now made this backup, or took it over as its `first`.
fn belongs_to(plan: &BackupPlan, queued_at: Timestamp, first: bool) -> bool {
    first || plan.turned_on_at.is_none_or(|at| at <= queued_at)
}

/// Scheduled backups that did not start yet go with their schedule, also one that a worker prepares: it
/// looks again before it sends the job. One that runs may finish.
async fn stop_waiting(site_ids: &[u64]) -> laravel::Result<()> {
    let ids = array(site_ids);
    let now = laravel::now().timestamp();
    db::query!(
        "UPDATE backups SET status = 'stopped', error = {TURNED_OFF}, finished_at = {now},
             clean_up_at = CASE WHEN upload_open THEN {now}::timestamptz END, updated_at = {now}
         WHERE site_id = ANY({ids}::bigint[]) AND status = 'queued' AND kind = 'database' AND trigger = 'schedule'"
    )
    .update()
    .await?;
    Ok(())
}

/// One line in the Diary for one choice. Several sites are in `names`.
async fn record(user: &User, choice: &Choice, sites: &[String]) -> laravel::Result<()> {
    if sites.is_empty() {
        return Ok(());
    }
    let mut meta = json!({ "every": choice.every, "keep_days": choice.keep_days });
    let target = match sites {
        [domain] => domain.clone(),
        _ => {
            meta["names"] = json!(sites);
            counted(sites.len() as u64, "site")
        }
    };
    AuditLog::user(user, "backup.plan", &target, "succeeded", Some(meta)).await?;
    Ok(())
}

/// Puts the backups that are due in line. Runs that were missed while the panel was down become
/// one, because one new backup is as good as three.
pub async fn start_due() -> laravel::Result<()> {
    if let Err(error) = Box::pin(plan_new_sites()).await {
        tracing::error!(%error, "could not plan the backups of new sites");
    }
    let due = BackupPlan::query()
        .filter(BackupPlan::site_id.is_not_in(crate::models::SiteMove::sites()))
        .filter(BackupPlan::site_id.is_in(Site::work_ids()))
        .filter(BackupPlan::site_id.is_in(Server::database_site_ids()))
        .filter(BackupPlan::next_run_at.le(laravel::now().timestamp()))
        .order_by(BackupPlan::next_run_at)
        .pluck(BackupPlan::site_id)
        .await?;
    for site_id in due {
        // One site's trouble must not keep the others waiting.
        if let Err(error) = Box::pin(start_one(site_id)).await {
            tracing::error!(site_id, %error, "could not start a scheduled backup");
        }
    }
    Ok(())
}

/// The locks make a second scheduler wait, and then find that the next run is in the future.
async fn start_one(site_id: u64) -> laravel::Result<()> {
    db::transaction(async |_| {
        let site = backups::lock_for_schedule(site_id).await?;
        let plan = BackupPlan::query()
            .filter(BackupPlan::site_id.eq(site_id))
            .lock_for_update()
            .first()
            .await?;
        let now = laravel::now().timestamp();
        let (Some(site), Some(mut plan)) = (site, plan) else {
            return Ok(());
        };
        let Some(mut due) = plan.next_run_at.filter(|at| *at <= now) else {
            return Ok(());
        };
        // One that is on its way may count for this run, but only once it is good.
        if Backup::busy_on(&site).exists().await? {
            return Ok(());
        }
        // Of several runs that waited, the last one says how new the data has to be.
        let mut next_run_at = BackupPlan::next_run(plan.every, &plan.time_zone, site.public_id, due)?;
        while let Some(at) = next_run_at.filter(|at| *at <= now) {
            due = at;
            next_run_at = BackupPlan::next_run(plan.every, &plan.time_zone, site.public_id, due)?;
        }
        if !Box::pin(settled(&site, plan.storage_connection_id, due, next_run_at)).await?
            && let Some(connection_id) = plan.storage_connection_id
        {
            match backups::saved_key(site.team_id).await? {
                Some(key) => {
                    let first = Box::pin(waits_for_first(&site)).await?;
                    backups::enqueue_scheduled(&site, connection_id, &key, first).await?;
                }
                None => tracing::warn!(site_id, "no backup without a saved backup key"),
            }
        }
        update!(plan { next_run_at }).await?;
        Ok(())
    })
    .await
}

/// The good backups that hold what the schedule copies, in the `place` where it goes. See [`counts_for`].
fn good_in(site: &Site, place: Option<u64>) -> db::Builder<Backup> {
    Backup::known().filter(Backup::site_id.eq(site.id) & ended_in(site, place, BackupStatus::Succeeded))
}

fn ended_in(site: &Site, place: Option<u64>, status: BackupStatus) -> db::Condition {
    Backup::status.eq(status) & Backup::storage_connection_id.eq(place) & Backup::database_kind.eq(&site.database_kind)
}

/// When the newest good backup of this schedule began.
///
/// `recent` are the newest backups of the site, which mostly have it.
pub async fn last_good_of(site: &Site, plan: &BackupPlan, recent: &[Backup]) -> laravel::Result<Option<Timestamp>> {
    let place = plan.storage_connection_id;
    let known = recent
        .iter()
        .filter(|backup| backup.status == BackupStatus::Succeeded && counts_for(backup, site, place))
        .filter_map(|backup| backup.started_at)
        .max();
    if known.is_some() {
        return Ok(known);
    }
    let newest = good_in(site, plan.storage_connection_id)
        .order_by(Backup::started_at.desc())
        .order_by(Backup::id.desc())
        .first()
        .await?;
    Ok(newest.and_then(|backup| backup.started_at))
}

/// Why a schedule that fails does so: what the newest failed backup in its own place said since then. A good one
/// somewhere else, which a person made, does not settle that. `None` after the schedule went to another place,
/// until one fails there.
pub async fn failing_because(site: &Site, plan: &BackupPlan) -> laravel::Result<Option<String>> {
    let Some(since) = plan.failing_since else {
        return Ok(None);
    };
    let newest = newest_of(Backup::known(), Backup::site_id, site.id)
        .filter(ended_in(site, plan.storage_connection_id, BackupStatus::Failed) & Backup::finished_at.ge(since))
        .first()
        .await?;
    Ok(newest.and_then(|backup| backup.error))
}

/// Whether the run of `due` needs no backup of its own any more. The one after it is at `next`.
async fn settled(site: &Site, place: Option<u64>, due: Timestamp, next: Option<Timestamp>) -> laravel::Result<bool> {
    if good_in(site, place)
        .filter(Backup::started_at.ge(due.minus(COUNTS_MINUTES.minutes())))
        .exists()
        .await?
    {
        return Ok(true);
    }
    // The backup of the schedule that was still on its way when this run was due.
    let late = newest_of(Backup::known(), Backup::site_id, site.id)
        .filter(Backup::trigger.eq(BackupTrigger::Schedule) & Backup::finished_at.ge(due))
        .first()
        .await?;
    let Some(late) = late else {
        return Ok(false);
    };
    if late.status == BackupStatus::Stopped {
        return Ok(true);
    }
    // A server that is at work for as long as there is time between two runs gets a rest until the
    // next one.
    Ok(next.is_some_and(|next| late.worked() >= due.diff_in_seconds(&next)))
}

/// Notes on the plan how a backup ended. Returns whether the schedule is done with it, so it must
/// not run again. Call it with the site and the backup locked.
///
/// Only a good one in the place of the schedule says that the schedule works: a person can send one to another
/// bucket while its own refuses everything.
pub(super) async fn after(ended: &Backup, site: Option<&Site>) -> laravel::Result<bool> {
    let Some(site_id) = ended.site_id else {
        return Ok(true);
    };
    let plan = BackupPlan::query()
        .filter(BackupPlan::site_id.eq(site_id))
        .lock_for_update()
        .first()
        .await?;
    let scheduled = ended.trigger == BackupTrigger::Schedule;
    let Some(mut plan) = plan.filter(|plan| plan.every != BackupEvery::Off) else {
        return Ok(scheduled);
    };
    if ended.status == BackupStatus::Succeeded {
        if site.is_some_and(|site| counts_for(ended, site, plan.storage_connection_id)) {
            update!(plan {
                failing_since: None::<Timestamp>
            })
            .await?;
        }
        return Ok(true);
    }
    // Only the schedule has a second try, also when a person took it over.
    if ended.status != BackupStatus::Failed || ended.attempt < 2 {
        return Ok(false);
    }
    // One in another place, or of a schedule that was off since then, says nothing about the one of now. The same
    // holds for its first try: two failures count only in the same place.
    let place = plan.storage_connection_id;
    let of_now = belongs_to(&plan, ended.created_at, ended.first)
        && site.is_none_or(|site| counts_for(ended, site, place) && first_try_counts_for(ended, site, place));
    if of_now && plan.failing_since.is_none() {
        update!(plan {
            failing_since: ended.finished_at
        })
        .await?;
    }
    Ok(true)
}

/// A site whose team must hear something about its backups.
#[derive(db::FromRow)]
struct News {
    plan_id: i64,
    team_id: i64,
    site_id: Uuid,
    name: String,
    domain: String,
    last_good_at: Option<Timestamp>,
    reason: Option<String>,
    /// It failed twice, and nobody was told.
    failed: bool,
    /// There is no good backup for two days, and nobody was told.
    missing: bool,
    /// The team was told of a problem, and a backup in the place of the schedule worked after that.
    recovered: bool,
    told_failed: bool,
}

/// What each kind of message was last sent for this team.
#[derive(db::FromRow)]
struct LastTold {
    failed: Option<Timestamp>,
    missing: Option<Timestamp>,
    recovered: Option<Timestamp>,
}

/// The reason is the one of [`failing_because`]: only a backup in the place of the schedule can give it.
/// The CASE is for its order: only for the few schedules whose team waits for good news does PostgreSQL look
/// through the copies of the site.
async fn news(team: Option<i64>) -> laravel::Result<Vec<News>> {
    let runtimes = serde_json::to_value(Runtime::KNOWN)?;
    let long_ago = laravel::now().minus(MISSING_AFTER_DAYS.days()).timestamp();
    db::query!(
        "SELECT * FROM (
            SELECT plans.id AS plan_id, plans.team_id, sites.public_id AS site_id, sites.name, sites.domain,
                good.started_at AS last_good_at,
                (SELECT error FROM backups WHERE site_id = plans.site_id AND status = 'failed' AND kind = 'database'
                    AND storage_connection_id = plans.storage_connection_id AND database_kind = sites.database_kind
                    AND finished_at >= COALESCE(plans.failing_since, good.finished_at, plans.turned_on_at)
                    ORDER BY id DESC LIMIT 1) AS reason,
                plans.failing_since IS NOT NULL
                    AND (plans.failed_told_at IS NULL OR plans.failed_told_at < plans.failing_since) AS failed,
                since.at <= {long_ago}
                    AND (plans.missing_told_at IS NULL
                        OR plans.missing_told_at < GREATEST(good.finished_at, plans.turned_on_at)) AS missing,
                CASE WHEN plans.failing_since IS NULL AND told.at IS NOT NULL
                    AND (plans.recovered_told_at IS NULL OR plans.recovered_told_at < told.at)
                THEN EXISTS (
                    SELECT FROM backups WHERE site_id = plans.site_id AND status = 'succeeded' AND kind = 'database'
                        AND storage_connection_id = plans.storage_connection_id
                        AND database_kind = sites.database_kind AND finished_at >= told.at
                ) ELSE false END AS recovered,
                plans.failed_told_at IS NOT NULL
                    AND (plans.recovered_told_at IS NULL OR plans.recovered_told_at < plans.failed_told_at) AS told_failed
            FROM backup_plans plans
            JOIN sites ON sites.id = plans.site_id AND sites.removing_at IS NULL
            LEFT JOIN LATERAL (
                SELECT started_at, finished_at FROM backups WHERE site_id = plans.site_id AND status = 'succeeded' AND kind = 'database'
                ORDER BY started_at DESC, id DESC LIMIT 1
            ) good ON true
            CROSS JOIN LATERAL (SELECT GREATEST(good.started_at, plans.turned_on_at) AS at) since
            CROSS JOIN LATERAL (SELECT GREATEST(plans.failed_told_at, plans.missing_told_at) AS at) told
            WHERE jsonb_exists({runtimes}::jsonb, sites.runtime)
                AND plans.every <> 'off' AND ({team}::bigint IS NULL OR plans.team_id = {team})
        ) plans
        WHERE failed OR missing OR recovered
        ORDER BY domain, plan_id"
    )
    .select_as()
    .await
}

/// Every minute: tells teams once that backups fail, that there is no good one, and that they work
/// again.
pub async fn tell() -> laravel::Result<()> {
    let mut teams: Vec<i64> = news(None).await?.iter().map(|news| news.team_id).collect();
    teams.sort_unstable();
    teams.dedup();
    for team_id in teams {
        if let Err(error) = Box::pin(tell_team(team_id)).await {
            tracing::error!(team_id, %error, "could not tell a team about its backups");
        }
    }
    Ok(())
}

/// The messages and the note that they were sent are saved together, behind a lock on the team's
/// plans. So a second scheduler finds nothing left to say.
async fn tell_team(team_id: i64) -> laravel::Result<()> {
    db::transaction(async |_| {
        BackupPlan::query()
            .filter(BackupPlan::team_id.eq(u64::try_from(team_id)?) & BackupPlan::every.ne(BackupEvery::Off))
            .order_by(BackupPlan::id)
            .lock_for_update()
            .pluck(BackupPlan::id)
            .await?;
        let last: LastTold = db::query!(
            "SELECT max(failed_told_at) AS failed, max(missing_told_at) AS missing, max(recovered_told_at) AS recovered
             FROM backup_plans WHERE team_id = {team_id}"
        )
        .select_one_as()
        .await?
        .or_abort(404)?;
        let now = laravel::now().timestamp();
        let recently = laravel::now().minus(TOLD_EVERY_MINUTES.minutes()).timestamp();
        let may = |told: Option<Timestamp>| told.is_none_or(|at| at <= recently);
        let team = u64::try_from(team_id)?;
        let news = news(Some(team_id)).await?;
        let of = |which: fn(&News) -> bool| news.iter().filter(move |news| which(news)).collect::<Vec<_>>();

        let failed = of(|news| news.failed);
        if !failed.is_empty() && may(last.failed) {
            let ids = array(failed.iter().map(|news| news.plan_id));
            db::query!("UPDATE backup_plans SET failed_told_at = {now} WHERE id = ANY({ids}::bigint[])")
                .update()
                .await?;
            Box::pin(notify(backups_failed(team, &sites_of(&failed)))).await?;
        }
        let missing = of(|news| news.missing);
        if !missing.is_empty() && may(last.missing) {
            let ids = array(missing.iter().map(|news| news.plan_id));
            db::query!("UPDATE backup_plans SET missing_told_at = {now} WHERE id = ANY({ids}::bigint[])")
                .update()
                .await?;
            Box::pin(notify(backups_missing(team, &sites_of(&missing)))).await?;
        }
        if !may(last.recovered) {
            return Ok(());
        }
        // Apart, so a channel that only hears about missing backups gets no good news about others.
        for told_failed in [true, false] {
            let recovered: Vec<_> = news
                .iter()
                .filter(|news| news.recovered && news.told_failed == told_failed)
                .collect();
            if recovered.is_empty() {
                continue;
            }
            let ids = array(recovered.iter().map(|news| news.plan_id));
            db::query!("UPDATE backup_plans SET recovered_told_at = {now} WHERE id = ANY({ids}::bigint[])")
                .update()
                .await?;
            Box::pin(notify(backups_recovered(team, &sites_of(&recovered), told_failed))).await?;
        }
        Ok(())
    })
    .await
}

fn sites_of(news: &[&News]) -> Vec<FailedBackups> {
    news.iter()
        .map(|news| FailedBackups {
            site: news.site_id,
            name: news.name.clone(),
            domain: news.domain.clone(),
            reason: news.reason.clone(),
            last_good_at: news.last_good_at,
        })
        .collect()
}
