//! The newest row of each parent. `latest_of_many` finds it by reading all rows of every parent, which
//! gets slower with the years, and takes minutes while PostgreSQL believes that the table is empty. Here the index gives one row for each, and only those are loaded.
//!
//! Ask for the newest by time. With `ORDER BY id DESC LIMIT 1` PostgreSQL may walk back through the whole
//! table by its primary key, looking for a parent that has no rows yet or only old ones. Where the id has to
//! decide, [`newest_of`] and [`oldest_of`] read the index of the parent and the id.

use laravel::db::{self, Builder, Decode};
use laravel::model::{Column, ComparableTo, Model};
use laravel::prelude::*;

use crate::models::{Deployment, Server, ServerMetric, Site};

/// The rows of one parent, the newest first by id. With an index of `parent` and the id it reads only what it gives,
/// and with another index of `parent` the rows of that parent.
///
/// With `parent = 7` PostgreSQL knows that the order by `parent` says nothing, so it may take the primary key again.
/// `BETWEEN 7 AND 7` finds the same rows, and the primary key does not have them in this order.
pub fn newest_of<M: Model, T: Decode>(rows: Builder<M>, parent: Column<M, T>, id: u64) -> Builder<M>
where
    u64: ComparableTo<T>,
{
    rows.filter(parent.between(id, id))
        .order_by(parent.desc())
        .order_by(M::META.key.desc())
}

/// [`newest_of`] from the other end.
pub fn oldest_of<M: Model, T: Decode>(rows: Builder<M>, parent: Column<M, T>, id: u64) -> Builder<M>
where
    u64: ComparableTo<T>,
{
    rows.filter(parent.between(id, id))
        .order_by(parent.asc())
        .order_by(M::META.key.asc())
}

impl Server {
    pub async fn load_latest_metric(servers: &mut [Server]) -> laravel::Result<()> {
        let parents = db_array(servers.iter().map(|server| server.id));
        let newest = db::query!(
            "SELECT newest.id FROM unnest({parents}::bigint[]) AS parent(id)
             CROSS JOIN LATERAL (
                SELECT id FROM server_metrics WHERE server_id = parent.id ORDER BY captured_at DESC, id DESC LIMIT 1
             ) AS newest"
        )
        .select_as::<i64>()
        .await?;
        servers
            .load_where(Server::latest_metric, ServerMetric::id.is_in(unsigned(newest)))
            .await
    }
}

impl Site {
    /// With the release of each deployment.
    pub async fn load_latest_deployment(sites: &mut [Site]) -> laravel::Result<()> {
        let parents = db_array(sites.iter().map(|site| site.id));
        let newest = db::query!(
            "SELECT newest.id FROM unnest({parents}::bigint[]) AS parent(id)
             CROSS JOIN LATERAL (
                SELECT id FROM deployments WHERE site_id = parent.id ORDER BY created_at DESC, id DESC LIMIT 1
             ) AS newest"
        )
        .select_as::<i64>()
        .await?;
        let newest = unsigned(newest);
        sites
            .load(
                Site::latest_deployment
                    .query(move |deployments| deployments.filter(Deployment::id.is_in(newest.clone())))
                    .with(Deployment::release),
            )
            .await
    }
}

impl Site {
    pub async fn load_latest_check(sites: &mut [Site]) -> laravel::Result<()> {
        let parents = db_array(sites.iter().map(|site| site.id));
        sites
            .load_where(
                Site::latest_check,
                db::raw!(
                    "health_checks.id IN (
                        SELECT newest.id FROM unnest({parents}::bigint[]) AS parent(id)
                        CROSS JOIN LATERAL (
                            SELECT id FROM health_checks WHERE site_id = parent.id
                            ORDER BY checked_at DESC, id DESC LIMIT 1
                        ) AS newest
                    )"
                ),
            )
            .await
    }
}

/// A list as PostgreSQL reads it, because the driver sends a `Vec` as JSON.
fn db_array(ids: impl Iterator<Item = u64>) -> String {
    let ids: Vec<String> = ids.map(|id| id.to_string()).collect();
    format!("{{{}}}", ids.join(","))
}

fn unsigned(ids: Vec<i64>) -> Vec<u64> {
    ids.into_iter().map(i64::cast_unsigned).collect()
}
