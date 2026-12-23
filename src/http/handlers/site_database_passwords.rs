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
    /// Sokmo tries again by itself, because a server was away.
    pub waiting: bool,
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
        Ok(Some(Self {
            id: change.id,
            state: change.state,
            waiting: change.finished_at.is_none() && !change.holds_site,
            at: change.finished_at.unwrap_or(change.created_at),
            error: change.error,
        }))
    }
}

pub async fn store(Authenticated(user): Authenticated<User>, site: Site) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::update, &site).await?;
    Box::pin(database_passwords::start(&user, &site)).await?;
    Ok(redirect!(super::sites::show, site, "database"))
}
