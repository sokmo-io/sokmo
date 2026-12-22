use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("backup_plans", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.foreign_id("site_id").unique().constrained().cascade_on_delete();
            // Kept when the plan is off, so turning it on again starts from the last choice.
            table
                .foreign_id("storage_connection_id")
                .nullable()
                .constrained()
                .null_on_delete();
            table.string("every").length(20);
            table.small_integer("keep_days");
            table.string("time_zone").length(64);
            table.timestamp("next_run_at").nullable();
            table.timestamp("turned_on_at").nullable();
            table.string("turned_on_by").nullable();
            table.timestamp("failing_since").nullable();
            table.timestamp("failed_told_at").nullable();
            table.timestamp("missing_told_at").nullable();
            table.timestamp("recovered_told_at").nullable();
            table.timestamps();

            table.index("team_id");
            table.index("storage_connection_id");
        })
        .await?;
    // The plan that a team's new sites get.
    tx.schema()
        .create("backup_defaults", |table| {
            table.id();
            table.foreign_id("team_id").unique().constrained().cascade_on_delete();
            table
                .foreign_id("storage_connection_id")
                .nullable()
                .constrained()
                .null_on_delete();
            table.string("every").length(20);
            table.small_integer("keep_days");
            table.string("time_zone").length(64);
            table.string("chosen_by");
            table.timestamps();

            table.index("storage_connection_id");
        })
        .await?;
    tx.schema()
        .alter("backups", |table| {
            table.string("trigger").length(20).default("manual");
            table.small_integer("attempt").default(1);
            table.small_integer("deploy_stops").default(0);
            table.string("stopping").length(20).nullable();
            table.timestamp("start_after").nullable();
            table.timestamp("restore_tested_at").nullable();
        })
        .await?;
    for statement in [
        "CREATE INDEX backup_plans_due ON backup_plans (next_run_at) WHERE every <> 'off'",
        "CREATE INDEX backups_good_per_site ON backups (site_id, finished_at DESC, id DESC) WHERE status = 'succeeded'",
        "CREATE INDEX backups_expired ON backups (storage_connection_id, clean_up_at) WHERE status = 'expired'",
        // A channel that hears when a site is down must hear when its backups fail.
        r#"UPDATE notification_channels SET events = events || '["backup_failed", "backup_missing"]'
           WHERE events @> '["site_down"]'"#,
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
