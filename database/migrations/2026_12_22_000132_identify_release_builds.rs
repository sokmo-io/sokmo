use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("releases", |table| {
            table.drop_unique(["site_id", "sha"]);
            table.big_integer("build_id").nullable();
            table.integer("kept_position").nullable();
            table.unique(["site_id", "sha", "build_id"]);
            table.index(["site_id", "kept_position"]);
        })
        .await?;
    tx.query(
        "ALTER TABLE releases ADD CONSTRAINT releases_build_matches_artifact
              CHECK (build_id IS NULL OR (build_id > 0 AND build_id IS NOT DISTINCT FROM github_artifact_id))",
    )
    .statement()
    .await?;
    tx.query("CREATE UNIQUE INDEX releases_legacy_sha ON releases (site_id, sha) WHERE build_id IS NULL")
        .statement()
        .await?;

    backfill(tx).await
}

// Keep rollback available until the first server poll reads the markers.
pub async fn backfill(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(
        "WITH ranked AS (
            SELECT r.id, row_number() OVER (
                PARTITION BY r.site_id
                ORDER BY (r.id = s.current_release_id) DESC, last_switch.id DESC NULLS LAST, r.id DESC
            ) AS position
            FROM releases r JOIN sites s ON s.id = r.site_id
            LEFT JOIN LATERAL (
                SELECT max(id) AS id FROM deployments
                WHERE release_id = r.id AND status IN ('succeeded', 'rolled_back')
            ) last_switch ON true
            WHERE r.build_id IS NULL
        )
        UPDATE releases SET kept_position = ranked.position
        FROM ranked WHERE releases.id = ranked.id AND ranked.position <= 5",
    )
    .statement()
    .await?;
    Ok(())
}
