use laravel::db::Transaction;

/// These rows are about the person who did it, and the name of that person stands in the row already.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.query(
        "UPDATE audit_logs SET target = ''
         WHERE actor_type = 'user' AND target <> ''
           AND action IN ('two_factor.enable', 'two_factor.disable', 'login', 'sessions.revoke')",
    )
    .statement()
    .await?;
    Ok(())
}
