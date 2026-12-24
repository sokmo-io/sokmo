//! An open outage as the pages show it: what is down, since when, and who is on it.

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::notifications::Outage;

#[derive(Serialize)]
pub struct OutageRow {
    id: Uuid,
    /// `site`, `server` or `database`.
    kind: &'static str,
    name: String,
    url: String,
    since: Timestamp,
    reacted_at: Option<Timestamp>,
    /// Who is on it, or `None` when nobody is or their account is gone.
    reacted_by: Option<String>,
}

impl OutageRow {
    pub async fn open_for_team(team_id: u64) -> laravel::Result<Vec<Self>> {
        let outages = Outage::open_for_team(team_id)
            .with((Outage::site, Outage::server, Outage::reacted_by))
            .order_by(Outage::started_at)
            .get()
            .await?;
        Ok(outages.into_iter().map(Self::new).collect())
    }

    pub async fn for_site(team_id: u64, site_id: u64) -> laravel::Result<Option<Self>> {
        let outages = Outage::open_for_team(team_id).filter(Outage::site_id.eq(site_id));
        Ok(outages
            .with((Outage::site, Outage::server, Outage::reacted_by))
            .first()
            .await?
            .map(Self::new))
    }

    /// Its own, or that of a database program there.
    pub async fn for_server(team_id: u64, server_id: u64) -> laravel::Result<Option<Self>> {
        let outages = Outage::open_for_team(team_id).filter(Outage::server_id.eq(server_id));
        Ok(outages
            .order_by(db::raw!("database_kind IS NOT NULL"))
            .with((Outage::site, Outage::server, Outage::reacted_by))
            .first()
            .await?
            .map(Self::new))
    }

    fn new(outage: Outage) -> Self {
        Self {
            id: outage.public_id,
            kind: match (outage.site_id, outage.database()) {
                (Some(_), _) => "site",
                (None, Some(_)) => "database",
                (None, None) => "server",
            },
            name: outage.name(),
            url: outage.path(),
            since: outage.started_at,
            reacted_at: outage.reacted_at,
            reacted_by: outage.reacted_by.as_ref().map(|user| user.name.clone()),
        }
    }
}
