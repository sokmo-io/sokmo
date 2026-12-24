//! The last known size of each site's database. A page shows it and never waits for a server: the panel
//! asks once an hour, and keeps what other questions bring along.

use std::collections::HashMap;

use laravel::cache;
use laravel::db;
use laravel::time::ToSpan;
use sokmo_engine::agent::RemoteDatabase;
use sokmo_engine::database::DatabaseKind;

use crate::models::{Server, ServerRole, SetupStatus, Site, SiteDatabase};
use crate::services::commands;
use crate::services::remote::Connection;
use crate::services::site_data;

/// Asks a server for the sizes of the databases it keeps, at most once an hour, also when it fails.
pub async fn refresh(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if server.role == ServerRole::App || !server.on_agent() {
        return Ok(());
    }
    let sites = kept_on(server).await?;
    if sites.is_empty() || !cache::add(&format!("server:{}:database-sizes", server.id), true, 1.hours()).await? {
        return Ok(());
    }
    let command = if server.role == ServerRole::Database {
        RemoteDatabase::Sizes {}.command()?
    } else {
        let (postgres, others): (Vec<_>, Vec<_>) = sites
            .iter()
            .partition(|site| site.database_program() == DatabaseKind::Postgresql);
        let targets: Vec<_> = postgres.iter().filter_map(|site| site.target().ok()).collect();
        site_data::sizes(&targets, connection.agent(), !others.is_empty())
    };
    let answer = commands::capture_data(&*connection.runner, &command).await?;
    if !answer.succeeded {
        return Err(laravel::Error::msg(format!(
            "The server did not finish ({}): {}",
            answer.exit,
            answer.last_line()
        )));
    }
    keep(server, &parse(&answer.lines)).await
}

/// The sites whose database is on this server.
async fn kept_on(server: &Server) -> laravel::Result<Vec<Site>> {
    let here = if server.role == ServerRole::Database {
        Site::database_server_id.eq(server.id) & Site::database_network.is_not_null()
    } else {
        Site::server_id.eq(server.id) & Site::database.eq("local")
    };
    Site::query()
        .filter(here)
        .filter(Site::id.is_in(SiteDatabase::query().select_column(SiteDatabase::site_id)))
        .filter(Site::setup_status.eq(SetupStatus::Ok) & Site::removing_at.is_null())
        .get()
        .await
}

/// Lines of `name|bytes`. Anything else is left out.
pub fn parse(lines: &[String]) -> HashMap<String, u64> {
    lines
        .iter()
        .filter_map(|line| {
            let (name, bytes) = line.split_once('|')?;
            Some((name.to_owned(), bytes.parse().ok()?))
        })
        .collect()
}

/// Remembers the sizes of the databases on this server, by the name of the database. A server speaks
/// only about what it keeps.
pub async fn keep(server: &Server, sizes: &HashMap<String, u64>) -> laravel::Result<()> {
    if sizes.is_empty() {
        return Ok(());
    }
    let (server_id, now) = (i64::try_from(server.id)?, laravel::now().timestamp());
    let sizes = serde_json::to_value(sizes)?;
    db::query!(
        "UPDATE site_databases d SET bytes = size.value::bigint, measured_at = {now}
         FROM jsonb_each_text({sizes}::jsonb) AS size, sites s
         WHERE s.id = d.site_id AND d.name = size.key
            AND CASE WHEN s.database = 'server' THEN s.database_server_id ELSE s.server_id END = {server_id}"
    )
    .statement()
    .await?;
    Ok(())
}

/// One site's answer, or none when the numbers are those of another database now.
pub async fn keep_one(site_id: u64, bytes: Option<u64>) -> laravel::Result<()> {
    let bytes = bytes.map(i64::try_from).transpose()?;
    let (site_id, now) = (i64::try_from(site_id)?, laravel::now().timestamp());
    let measured_at = bytes.map(|_| now);
    db::query!("UPDATE site_databases SET bytes = {bytes}, measured_at = {measured_at} WHERE site_id = {site_id}")
        .statement()
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lines_with_a_name_and_a_number_count() {
        let lines = ["shop|2048", "psql: error", "blog|much", "api|0"].map(str::to_owned);
        assert_eq!(parse(&lines), HashMap::from([("shop".into(), 2048), ("api".into(), 0)]));
    }
}
