use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_uptime_days", |table| {
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.date("day").index();
            table.integer("checks");
            table.integer("passed");

            table.unique(["site_id", "day"]);
        })
        .await?;

    tx.query(
        "INSERT INTO site_uptime_days (site_id, day, checks, passed)
         SELECT site_id, checked_at::date, COUNT(*), COUNT(*) FILTER (WHERE status_code = 200)
         FROM health_checks
         GROUP BY site_id, checked_at::date",
    )
    .statement()
    .await?;

    Ok(())
}
