//! Lists that keep themselves up to date. A page says when it last read the list, and only gets
//! the sites that may look different since then.

use laravel::db::Builder;
use laravel::inertia::{IntoProp, Prop};
use laravel::prelude::*;
use laravel::time::{Dates, Timestamp};

use crate::actions::health::Unchecked;
use crate::models::{Deployment, HealthCheck, Site, SiteFavicon};

/// The `read_at` of the list the page has. Without it a page gets the whole list.
pub const SINCE_HEADER: &str = "x-sokmo-since";

/// Another process may still be saving a row it stamped a moment ago, and the rows keep whole seconds.
const OVERLAP_SECONDS: i64 = 10;

pub struct Changes {
    since: Option<Timestamp>,
    pub read_at: Timestamp,
}

impl Changes {
    /// Make it before the list is read. A list from another day comes whole, because what it says about a date, such as
    /// the last security fixes of a version, changes at midnight and not with a row.
    pub fn asked_by(request: &Request) -> Self {
        let read_at = laravel::now().timestamp();
        let day = |at: Timestamp| at.as_second().div_euclid(24 * 60 * 60);
        Self {
            since: request
                .header(SINCE_HEADER)
                .and_then(|since| since.parse::<Timestamp>().ok())
                .filter(|since| day(*since) == day(read_at))
                .map(|since| since.minus(OVERLAP_SECONDS.seconds())),
            read_at,
        }
    }

    pub fn since(&self) -> Option<Timestamp> {
        self.since
    }

    /// For a page that has to get the whole list again.
    #[must_use]
    pub fn whole(self) -> Self {
        Self { since: None, ..self }
    }

    pub fn is_partial(&self) -> bool {
        self.since.is_some()
    }

    pub async fn of(&self, team_id: u64, sites: Builder<Site>) -> laravel::Result<Builder<Site>> {
        let Some(since) = self.since else {
            return Ok(sites);
        };
        let unchecked = Unchecked::of_team(team_id).await?.after(since);
        Ok(sites.filter(
            Site::updated_at.ge(since)
                | Site::health_checks.exists_where(HealthCheck::checked_at.ge(since))
                | Site::id.is_in(unchecked)
                | Site::deployments.exists_where(Deployment::updated_at.ge(since))
                | Site::favicon.exists_where(SiteFavicon::updated_at.ge(since)),
        ))
    }

    /// The rows as a prop: the whole list, or the changed ones, which replace those with the same `id`.
    pub fn prop(&self, rows: impl IntoProp) -> Prop {
        rows.into_prop()
            .when(self.since.is_some(), |rows| rows.merge().match_on("id"))
    }
}
