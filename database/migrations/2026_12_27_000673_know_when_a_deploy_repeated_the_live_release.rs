use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("deployments", |table| {
            table.boolean("was_live").default(false);
        })
        .await?;
    backfill(tx).await
}

/// Those from before read as the first deploy of their site. One that may have put another release live in between
/// leaves it open.
pub async fn backfill(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(
        "UPDATE deployments SET was_live = true
         WHERE previous_release_id IS NULL AND (status = 'succeeded' OR cause = 'domain')
           AND release_id = (
               SELECT CASE WHEN before.status = 'succeeded' OR before.cause = 'domain' THEN before.release_id END
               FROM deployments before
               WHERE before.site_id = deployments.site_id AND before.id < deployments.id
                 AND before.status <> 'rolled_back'
                 AND (before.status = 'succeeded' OR before.cause = 'domain' OR EXISTS (
                     SELECT 1 FROM deployment_steps step
                     WHERE step.deployment_id = before.id
                       AND (step.key = 'switch' AND step.status IN ('running', 'ok', 'failed')
                            OR step.status = 'failed' AND step.duration_ms IS NULL)))
               ORDER BY before.id DESC LIMIT 1
           )",
    )
    .update()
    .await?;
    tx.query(
        "UPDATE deployment_changes SET source = 'same'
         FROM deployments
         WHERE deployments.id = deployment_changes.deployment_id AND deployments.was_live
           AND deployment_changes.source = 'first'",
    )
    .update()
    .await?;
    Ok(())
}
