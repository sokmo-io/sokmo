use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("deployments", |table| {
            table.timestamp("release_check_started_at").nullable();
        })
        .await?;
    tx.schema()
        .alter("servers", |table| {
            table.timestamp("agent_switch_started_at").nullable();
            table.timestamp("provision_started_at").nullable();
            table.uuid("maintenance_id").nullable();
            table.boolean("maintenance_claimed").default(false);
        })
        .await?;

    backfill(tx).await
}

pub async fn backfill(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Old workers may just have claimed a job. Give them a full timeout from the upgrade.
    tx.query(
        "UPDATE servers SET
            agent_switch_started_at = CASE WHEN switching_agent THEN CURRENT_TIMESTAMP AT TIME ZONE 'UTC' END,
            provision_started_at = CASE WHEN status = 'provisioning' THEN CURRENT_TIMESTAMP AT TIME ZONE 'UTC' END
         WHERE switching_agent OR status = 'provisioning'",
    )
    .statement()
    .await?;
    Ok(())
}
