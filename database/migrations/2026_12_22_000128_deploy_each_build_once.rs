use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("deployments", |table| {
            table.big_integer("github_run_id").nullable();
            table.big_integer("github_run_attempt").nullable();
        })
        .await?;
    tx.schema()
        .alter("github_deliveries", |table| {
            table.jsonb("pending_build").nullable();
        })
        .await?;

    // A deploy job from before this version may still be retried, so the deployments of recent
    // builds get their build too. That version recorded each one as `workflow_run:<run>:<attempt>`.
    tx.query(
        "UPDATE deployments SET github_run_id = started.run_id, github_run_attempt = started.run_attempt
         FROM (
             SELECT DISTINCT ON (d.site_id, r.github_run_id, build.run_attempt)
                 d.id, r.github_run_id AS run_id, build.run_attempt
             FROM deployments d
             JOIN releases r ON r.id = d.release_id
             CROSS JOIN LATERAL (
                 SELECT split_part(delivery_id, ':', 3)::bigint AS run_attempt
                 FROM github_deliveries
                 WHERE event = 'workflow_run'
                     AND starts_with(delivery_id, 'workflow_run:' || r.github_run_id || ':')
                     AND created_at <= d.created_at
                 ORDER BY id DESC
                 LIMIT 1
             ) AS build
             WHERE d.trigger = 'push' AND d.created_at > now() - interval '30 days'
             ORDER BY d.site_id, r.github_run_id, build.run_attempt, d.id
         ) AS started
         WHERE deployments.id = started.id",
    )
    .statement()
    .await?;

    tx.schema()
        .alter("deployments", |table| {
            table.unique(["site_id", "github_run_id", "github_run_attempt"]);
        })
        .await
}
