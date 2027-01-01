use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::database_passwords;
use crate::models::{PasswordChangeState, Site, SitePasswordChange, SitePolicy, User};

/// The last change of the database password, while it still says something.
#[derive(Debug, Serialize)]
pub struct PasswordChange {
    pub id: u64,
    pub state: PasswordChangeState,
    pub error: Option<String>,
    pub repair: bool,
    pub waiting: bool,
    pub retry_queued: bool,
    pub unfinished: bool,
    pub at: Timestamp,
}

impl PasswordChange {
    pub async fn load(site_id: u64) -> laravel::Result<Option<Self>> {
        let Some(change) = SitePasswordChange::latest(site_id).await? else {
            return Ok(None);
        };
        let days = match change.state {
            PasswordChangeState::Done => 1,
            _ => 7,
        };
        if change.finished_at.is_some_and(|at| at.plus(days.days()).is_past()) {
            return Ok(None);
        }
        let repair = database_passwords::repair(&change);
        Ok(Some(Self {
            id: change.id,
            state: change.state,
            waiting: change.waiting(),
            retry_queued: change.state == PasswordChangeState::Undoing
                && !change.holds_site
                && change.seen_at.is_none(),
            repair: repair.is_some(),
            unfinished: change.finished_at.is_none(),
            at: change.finished_at.unwrap_or(change.created_at),
            error: repair.or(change.error),
        }))
    }
}

pub async fn store(Authenticated(user): Authenticated<User>, site: Site) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::update, &site).await?;
    Box::pin(database_passwords::start(&user, &site)).await?;
    Ok(redirect!(super::sites::show, site, "database"))
}

pub mod retries {
    use super::*;

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        site: Site,
        Params((_, change_id)): Params<(String, u64)>,
    ) -> laravel::Result<Redirect> {
        user.authorize(SitePolicy::update, &site).await?;
        Box::pin(database_passwords::retry(&site, change_id)).await?;
        Ok(redirect!(super::super::sites::show, site, "database"))
    }
}
