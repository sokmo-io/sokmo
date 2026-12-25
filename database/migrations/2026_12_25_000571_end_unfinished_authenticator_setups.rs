use laravel::db::Transaction;

/// A setup belongs to the browser that started it now. One from before is started again with a new code.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.query("UPDATE users SET two_factor_secret = NULL WHERE two_factor_secret IS NOT NULL AND two_factor_confirmed_at IS NULL")
        .statement()
        .await?;
    Ok(())
}
