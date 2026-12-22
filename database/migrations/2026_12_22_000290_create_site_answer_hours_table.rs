use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_answer_hours", |table| {
            table.foreign_id("site_id").constrained().cascade_on_delete();
            // The start of the hour in UTC, so a change of the clocks neither joins nor splits an hour.
            table.timestamp("hour").index();
            table.integer("checks");

            table.unique(["site_id", "hour"]);
        })
        .await?;

    // Every answer time of the hour in ms, not its median: the median of a week cannot be made from medians.
    tx.query("ALTER TABLE site_answer_hours ADD COLUMN times smallint[] NOT NULL")
        .statement()
        .await?;

    tx.query(
        "INSERT INTO site_answer_hours (site_id, hour, checks, times)
         SELECT site_id, date_trunc('hour', checked_at), COUNT(*),
            COALESCE(array_agg(LEAST(response_ms, 32767)::smallint)
                FILTER (WHERE status_code = 200 AND response_ms IS NOT NULL), '{}')
         FROM health_checks
         GROUP BY site_id, date_trunc('hour', checked_at)",
    )
    .statement()
    .await?;

    Ok(())
}
