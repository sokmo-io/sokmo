use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Existing non-local keys still permit loopback. Queue them for the normal metrics retry.
    tx.query(
        "UPDATE sites SET ssh_keys_version = ssh_keys_version + 1
         WHERE database <> 'local' AND EXISTS (SELECT 1 FROM site_ssh_keys WHERE site_id = sites.id)",
    )
    .statement()
    .await?;
    Ok(())
}
