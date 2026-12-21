use laravel::db::{self, Connection};

macro_rules! index {
    ($name:literal, $definition:literal) => {
        (
            $name,
            concat!("DROP INDEX CONCURRENTLY ", $name),
            concat!("CREATE INDEX CONCURRENTLY ", $name, " ON ", $definition),
        )
    };
}

pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    for (name, drop, create) in [
        index!("deployments_site_id_id_index", "deployments (site_id, id)"),
        index!(
            "deployments_active_index",
            "deployments (site_id, status, started_at, created_at) WHERE status IN ('queued', 'running')"
        ),
        index!("sites_current_release_id_index", "sites (current_release_id)"),
        index!(
            "deployments_previous_release_id_index",
            "deployments (previous_release_id)"
        ),
        index!("site_ssh_keys_granted_by_id_index", "site_ssh_keys (granted_by_id)"),
        index!("connect_tokens_team_id_index", "connect_tokens (team_id)"),
        index!("connect_tokens_user_id_index", "connect_tokens (user_id)"),
        index!("oauth_grants_user_id_index", "oauth_grants (user_id)"),
        index!("oauth_tokens_replaced_by_index", "oauth_tokens (replaced_by)"),
    ] {
        // Resume an interrupted build without rebuilding completed indexes.
        match db::query!(
            db,
            "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass({name})"
        )
        .scalar::<bool>()
        .await?
        {
            Some(true) => continue,
            Some(false) => {
                db.query(drop).statement().await?;
            }
            None => (),
        }
        db.query(create).statement().await?;
    }
    Ok(())
}
