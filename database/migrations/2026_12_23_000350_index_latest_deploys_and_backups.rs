use laravel::db::{self, Connection};

/// The new index, and what to run for it.
macro_rules! index {
    ($name:literal, $definition:literal, instead of $old:literal) => {
        (
            $name,
            concat!("DROP INDEX CONCURRENTLY ", $name),
            concat!("CREATE INDEX CONCURRENTLY ", $name, " ON ", $definition),
            concat!("DROP INDEX CONCURRENTLY IF EXISTS ", $old),
        )
    };
}

/// Finds the last deploy of a release and the last backup of a storage without reading the others.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    for (name, drop, create, drop_old) in [
        index!(
            "deployments_release_id_id_index",
            "deployments (release_id, id)",
            instead of "deployments_release_id_index"
        ),
        index!(
            "backups_storage_connection_id_id_index",
            "backups (storage_connection_id, id)",
            instead of "backups_storage_connection_id_index"
        ),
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
        db.query(drop_old).statement().await?;
    }
    Ok(())
}
