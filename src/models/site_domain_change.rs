use laravel::db::Condition;
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Site;

/// What a domain of a site does besides being the main one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DomainRole {
    /// Shows the same site.
    Serve,
    /// Sends visitors to the main domain.
    Redirect,
    #[serde(other)]
    Unknown,
}

impl DomainRole {
    pub const CHOICES: [Self; 2] = [Self::Serve, Self::Redirect];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DomainChangeState {
    Queued,
    Running,
    Done,
    /// The site stayed on, or went back to, its old main domain.
    Failed,
    #[serde(other)]
    Unknown,
}

impl DomainChangeState {
    pub(crate) const ENDED: [Self; 2] = [Self::Done, Self::Failed];
}

/// One change of a site's main domain.
#[model]
pub struct SiteDomainChange {
    pub id: u64,
    pub site_id: u64,
    pub from_domain: String,
    pub to_domain: String,
    /// What the old main domain does afterwards.
    pub old_role: DomainRole,
    /// What the new one did before. Undo gives it back.
    pub new_role: DomainRole,
    /// Whether `APP_URL` changes too.
    #[default]
    pub app_url: bool,
    #[default]
    pub undo: bool,
    #[default]
    pub state: DomainChangeState,
    pub error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

impl SiteDomainChange {
    /// Longer than its job may run. After that nothing works on it any more.
    const LOST_AFTER_MINUTES: i64 = 45;
    const UNDO_DAYS: i64 = 7;
    /// Why one that no worker took in that time ends.
    pub const TOO_LATE: &str = "It waited too long for its turn, so nothing was changed. Try again.";

    pub async fn latest(site_id: u64) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::site_id.eq(site_id))
            .order_by(Self::id.desc())
            .first()
            .await
    }

    pub fn lost_before() -> Timestamp {
        laravel::now().minus(Self::LOST_AFTER_MINUTES.minutes()).timestamp()
    }

    pub(crate) fn readable(&self) -> bool {
        self.state != DomainChangeState::Unknown
            && self.old_role != DomainRole::Unknown
            && self.new_role != DomainRole::Unknown
    }

    pub(crate) fn known_names() -> Condition {
        let states = DomainChangeState::VARIANTS
            .iter()
            .copied()
            .filter(|state| *state != DomainChangeState::Unknown);
        Self::state.is_in(states)
            & Self::old_role.is_in(DomainRole::CHOICES)
            & Self::new_role.is_in(DomainRole::CHOICES)
    }

    pub(crate) fn pauses_checks() -> Condition {
        let running = Self::known_names() & Self::state.eq(DomainChangeState::Running);
        let open = Self::state.is_not_in(DomainChangeState::ENDED) & Self::updated_at.gt(Self::lost_before());
        running | (!Self::known_names() & open)
    }

    pub fn unfinished(&self) -> bool {
        !DomainChangeState::ENDED.contains(&self.state) && self.updated_at > Self::lost_before()
    }

    /// Whether the site can go back with one click.
    pub fn can_undo(&self, site: &Site) -> bool {
        self.state == DomainChangeState::Done
            && self.readable()
            && !self.undo
            && site.domain == self.to_domain
            && (site.aliases.contains(&self.from_domain) || site.redirects.contains(&self.from_domain))
            && self.updated_at.plus(Self::UNDO_DAYS.days()).is_future()
    }
}
