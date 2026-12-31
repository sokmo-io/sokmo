//! The nightly copy of the panel itself, on the Backups page of the team that looks after the panel.

pub mod files;

use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::ValidRequest;
use serde::Serialize;

use super::backup_nights::{self, NightState};
use crate::actions::backup_plans::MISSING_AFTER_DAYS;
use crate::actions::recovery_file::{self, Outdated};
use crate::actions::{panel_copies, panel_updates};
use crate::http::daily;
use crate::models::{BackupStatus, PanelCopy, PanelCopyPlan, StorageConnection, User};

/// How the copy of the panel is doing.
#[derive(Serialize)]
pub struct PanelCopyState {
    /// Null when nobody turned it on, or when its storage was removed.
    storage: Option<Place>,
    last_good: Option<Copy>,
    /// One is on its way, or waits for its second try.
    active: bool,
    /// The newest one has a status that only a newer panel knows.
    unknown: bool,
    /// Why there is no new good copy. Null while all is well.
    problem: Option<String>,
    /// How many nights in a row brought no copy, up to now.
    without: usize,
    downloaded_at: Option<Timestamp>,
    /// Why the file that was downloaded does not bring this panel back.
    file_outdated: Option<Outdated>,
    settings_unreadable: bool,
    /// Oldest first.
    nights: Vec<NightState>,
}

#[derive(Serialize)]
struct Place {
    id: Uuid,
    name: String,
    endpoint: String,
    bucket: String,
}

#[derive(Serialize)]
struct Copy {
    at: Timestamp,
    bytes: Option<i64>,
    /// The version that a new server starts with.
    release: String,
}

const MISSING: &str =
    "The copies did not start. Look at the queue of the panel: sudo systemctl status sokmo-maintenance";

impl PanelCopyState {
    /// `None` for everybody but an owner of the first team, on the page of that team.
    pub async fn of(user: &User) -> laravel::Result<Option<Self>> {
        if !panel_updates::is_panel_owner(user).await? || panel_copies::first_team().await?.id != user.current_team_id {
            return Ok(None);
        }
        let plan = PanelCopyPlan::query()
            .with(PanelCopyPlan::storage_connection)
            .first()
            .await?;
        let Some(plan) = plan.filter(|plan| plan.storage_connection_id.is_some()) else {
            return Ok(Some(Self {
                storage: None,
                last_good: None,
                active: false,
                unknown: false,
                problem: None,
                without: 0,
                downloaded_at: None,
                file_outdated: None,
                settings_unreadable: false,
                nights: Vec::new(),
            }));
        };
        let last_good = panel_copies::last_good(&plan).await?;
        let last_good_at = last_good.as_ref().and_then(|copy| copy.started_at);
        let newest = PanelCopy::query().order_by(PanelCopy::id.desc()).first().await?;
        let long_ago = laravel::now().minus(MISSING_AFTER_DAYS.days()).timestamp();
        // The next one starts within the minute, such as right after a restore. When it does not, nothing works here.
        let lately = laravel::now().minus(10.minutes()).timestamp();
        let due = plan.next_run_at <= laravel::now().timestamp() && plan.next_run_at > lately;
        let running = newest.as_ref().filter(|copy| copy.is_active());
        let active = due || running.is_some();
        let coming = due || running.is_some_and(|copy| copy.created_at > lately);
        let missing = !coming && last_good_at.max(Some(plan.turned_on_at)) <= Some(long_ago);
        let failed = !due && newest.as_ref().is_some_and(|copy| copy.status == BackupStatus::Failed);
        let problem = if plan.failing_since.is_some() || failed || missing {
            let last = PanelCopy::query()
                .filter(PanelCopy::status.eq(BackupStatus::Failed))
                .filter(PanelCopy::created_at.gt(last_good_at.unwrap_or(plan.turned_on_at)))
                .order_by(PanelCopy::id.desc())
                .first()
                .await?;
            Some(last.and_then(|copy| copy.error).unwrap_or_else(|| MISSING.to_owned()))
        } else {
            None
        };
        let own = recovery_file::own_settings().await?;
        let file_outdated = plan
            .storage_connection
            .as_ref()
            .and_then(|connection| recovery_file::outdated(&plan, connection, own.as_deref()));
        let nights = backup_nights::of_panel(&plan).await?;
        let nights: Vec<_> = nights.into_iter().map(|night| night.state).collect();
        let without = nights
            .iter()
            .rev()
            .skip_while(|night| matches!(night, NightState::Due | NightState::Running))
            .take_while(|night| matches!(night, NightState::Failed | NightState::Missed))
            .count();
        Ok(Some(Self {
            storage: plan.storage_connection.as_ref().map(Place::of),
            last_good: last_good.map(|copy| Copy {
                at: copy.started_at.unwrap_or(copy.created_at),
                bytes: copy.bytes,
                release: copy.release,
            }),
            active,
            unknown: newest.is_some_and(|copy| copy.status == BackupStatus::Unknown),
            problem,
            without,
            downloaded_at: plan.downloaded_at,
            file_outdated,
            settings_unreadable: own.is_none(),
            nights,
        }))
    }
}

impl Place {
    fn of(connection: &StorageConnection) -> Self {
        Self {
            id: connection.public_id,
            name: connection.name.clone(),
            endpoint: connection.endpoint.clone(),
            bucket: connection.bucket.clone(),
        }
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct PlanCopy {
    /// Which storage connection. Not needed when the team has only one.
    storage: Option<Uuid>,
}

/// Turns the nightly copy on, or sends it to another storage.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    form: ValidRequest<PlanCopy>,
) -> laravel::Result<Redirect> {
    let (input, request) = form.into_parts();
    panel_updates::authorize(&user).await?;
    let now = daily::local_now(&request);
    let zone = now.time_zone().iana_name().unwrap_or("UTC");
    let waits = Box::pin(panel_copies::turn_on(&user, input.storage, zone)).await?;
    let first = if waits {
        "Sokmo copies itself every night. The first copy starts once the one on its way has ended."
    } else {
        "Sokmo copies itself every night. The first copy starts now."
    };
    inertia::flash("success", first)?;
    Ok(Redirect::back())
}

/// Makes one more copy now.
pub async fn store(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    panel_updates::authorize(&user).await?;
    Box::pin(panel_copies::copy_now(&user)).await?;
    inertia::flash("success", "Copying Sokmo now.")?;
    Ok(Redirect::back())
}
