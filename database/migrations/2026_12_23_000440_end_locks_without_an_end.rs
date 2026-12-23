use laravel::db::Transaction;

/// Two jobs had a lock that never ended (#340). One that was left behind would block its server or
/// site for good, so it goes here.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("DELETE FROM cache_locks WHERE key LIKE '%laravel:unique:%' AND expiration > '9000-01-01'")
        .statement()
        .await?;
    Ok(())
}
