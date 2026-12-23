use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("backup_restores", |table| {
            table.string("purpose").length(20).default("keep");
            table.small_integer("attempt").default(1);
            table.integer("seconds").nullable();
        })
        .await?;
    tx.schema()
        .alter("backup_plans", |table| {
            table.timestamp("next_test_at").nullable();
            table.timestamp("test_failing_since").nullable();
            table.timestamp("test_failed_told_at").nullable();
            table.timestamp("test_recovered_told_at").nullable();
        })
        .await?;
    for statement in [
        // A test may run beside a restored database that a person keeps.
        "DROP INDEX backup_restores_one_per_site",
        "CREATE UNIQUE INDEX backup_restores_one_per_site ON backup_restores (site_id)
            WHERE purpose = 'keep' AND status NOT IN ('removed', 'failed', 'stopped')",
        "CREATE UNIQUE INDEX backup_restores_one_test ON backup_restores (site_id)
            WHERE purpose <> 'keep' AND finished_at IS NULL",
        // Every minute asks for these few, and tests make the table grow.
        "CREATE INDEX backup_restores_open ON backup_restores (server_id) WHERE finished_at IS NULL",
        // A channel that hears when backups fail must hear when one cannot be restored.
        r#"UPDATE notification_channels SET events = events || '["restore_test_failed"]'
           WHERE events @> '["backup_failed"]'"#,
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
