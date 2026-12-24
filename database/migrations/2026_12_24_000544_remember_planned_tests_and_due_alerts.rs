use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.query("ALTER TABLE backup_restores ADD COLUMN planned_at timestamp(6)")
        .statement()
        .await?;
    // A weekly test that waits now was due at the same minute as the site's next one, on the last night
    // before it got in line.
    tx.query(
        "UPDATE backup_restores tests SET planned_at = plans.next_test_at
            - ceil(extract(epoch FROM plans.next_test_at - tests.created_at) / 86400) * interval '1 day'
         FROM backup_plans plans
         WHERE plans.site_id = tests.site_id AND plans.next_test_at > tests.created_at
            AND tests.purpose = 'weekly_test' AND tests.finished_at IS NULL",
    )
    .statement()
    .await?;
    // Messages whose deliveries are not saved yet.
    tx.schema()
        .create("owed_notices", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.jsonb("notice");
            table.timestamps();

            table.index("team_id");
        })
        .await
}
