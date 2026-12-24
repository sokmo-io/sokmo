use laravel::db::{self, Connection};

/// The new index, and what to run for it.
macro_rules! index {
    ($name:literal, $definition:literal) => {
        (
            $name,
            concat!("DROP INDEX CONCURRENTLY ", $name),
            concat!("CREATE INDEX CONCURRENTLY ", $name, " ON ", $definition),
        )
    };
}

/// Finds the deploys and backups that changed since the last look of an open page, without reading the others.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    for (name, drop, create) in [
        index!(
            "deployments_site_id_updated_at_index",
            "deployments (site_id, updated_at)"
        ),
        index!("backups_team_id_updated_at_index", "backups (team_id, updated_at)"),
    ] {
        // Resume an interrupted build without rebuilding completed indexes.
        let valid = db::query!(
            db,
            "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass({name})"
        )
        .scalar::<bool>()
        .await?;
        if valid == Some(false) {
            db.query(drop).statement().await?;
        }
        if valid != Some(true) {
            db.query(create).statement().await?;
        }
    }
    Ok(())
}
