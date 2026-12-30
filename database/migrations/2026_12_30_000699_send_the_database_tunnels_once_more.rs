use laravel::db::Transaction;

/// The app server of a site may still open its tunnel to the server in `DATABASE_URL`, which can be somebody else's.
/// No job is made: the upkeep of each server sends the keys with the right address.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // In the order in which everything else locks sites.
    tx.query(
        "UPDATE sites SET ssh_keys_version = sites.ssh_keys_version + 1
         FROM (
             SELECT id FROM sites
             WHERE database_server_id IS NOT NULL
                 AND EXISTS (SELECT FROM site_ssh_keys WHERE site_id = sites.id)
             ORDER BY id FOR NO KEY UPDATE
         ) granted
         WHERE sites.id = granted.id",
    )
    .statement()
    .await?;
    Ok(())
}
