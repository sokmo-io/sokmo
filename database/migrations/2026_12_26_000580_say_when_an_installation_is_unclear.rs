use laravel::db::Transaction;

/// Before, an installation whose end nobody had heard was one that failed without a time.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for sql in [
        "ALTER TABLE server_databases DROP CONSTRAINT server_databases_state_known",
        "ALTER TABLE server_databases ADD CONSTRAINT server_databases_state_known
            CHECK (state IN ('installing', 'ready', 'failed', 'unclear'))",
        "UPDATE server_databases SET state = 'unclear'
            WHERE state = 'failed' AND job_id IS NOT NULL AND finished_at IS NULL",
    ] {
        tx.query(sql).statement().await?;
    }
    Ok(())
}
