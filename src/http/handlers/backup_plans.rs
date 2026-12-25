//! The schedule of one or more sites' backups.

use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{ValidRequest, invalid};

use crate::actions::backup_plans::{self, Choice};
use crate::http::daily;
use crate::models::{BackupEvery, BackupPolicy, KEEP_DAYS, KEEP_DAYS_DEFAULT, TeamRole, User, team_access};
use crate::services::confirmation;
use crate::support::counted;

#[laravel::input]
#[validate(authenticated)]
pub struct PlanBackups {
    #[validate(max_items(1000))]
    sites: Vec<Uuid>,
    #[validate(required)]
    every: BackupEvery,
    keep_days: Option<i16>,
    /// The storage connection. Only turning backups off goes without.
    storage: Option<Uuid>,
    /// Whether sites that get a database later get this plan too.
    new_sites: Option<bool>,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    form: ValidRequest<PlanBackups>,
) -> laravel::Result<Redirect> {
    let (input, request) = form.into_parts();
    user.authorize(BackupPolicy::plan, ()).await?;
    if input.sites.is_empty() && input.new_sites.is_none() {
        invalid!(sites => "Choose a site.");
    }
    let only_new = input.sites.is_empty();
    if input.keep_days.is_some_and(|days| !KEEP_DAYS.contains(&days)) {
        invalid!(keep_days => "Choose 7, 14, 30 or 90 days.");
    }
    let choice = Choice {
        every: input.every,
        keep_days: input.keep_days.unwrap_or(KEEP_DAYS_DEFAULT),
        storage: input.storage,
        new_sites: input.new_sites,
    };
    let now = daily::local_now(&request);
    let zone = now.time_zone().iana_name().unwrap_or("UTC");
    let can_shorten = team_access(&user, user.current_team_id, TeamRole::can_manage)
        .await?
        .allowed();
    let session = request.session()?;
    let may_shorten = || {
        if !can_shorten {
            invalid!(keep_days => "Only an admin can keep backups for a shorter time, because that deletes older ones.");
        }
        confirmation::require(session, &user)
    };
    let changed = Box::pin(backup_plans::configure(&user, input.sites, &choice, zone, &may_shorten)).await?;

    let of = match changed.sites.as_slice() {
        [domain] => domain.clone(),
        sites => counted(sites.len() as u64, "site"),
    };
    let mut message = match (only_new, changed.sites.is_empty(), choice.every) {
        (true, _, BackupEvery::Off) => "New sites get no backups by themselves.".to_owned(),
        (true, _, every) => format!("New sites are backed up {}.", every.words()),
        (_, true, _) => "Nothing changed.".to_owned(),
        (_, _, BackupEvery::Off) => format!("Backups of {of} are off. The ones you have stay."),
        (_, _, every) => format!(
            "Backing up {of} {}. Backups stay for {} days.",
            every.words(),
            choice.keep_days
        ),
    };
    match changed.first {
        0 => {}
        1 => message.push_str(" The first copy starts now."),
        _ => message.push_str(" The first copies start now, one site at a time on each server."),
    }
    if changed.without_database > 0 {
        let skipped = counted(changed.without_database, "site");
        message = format!("{message} Skipped {skipped} without a database.");
    }
    if changed.on_old_servers > 0 {
        let skipped = counted(changed.on_old_servers, "site");
        message = format!(
            "{message} Skipped {skipped}. {}",
            backup_plans::needs_agent(&changed.servers)
        );
    }
    inertia::flash("success", message)?;
    Ok(Redirect::back())
}
