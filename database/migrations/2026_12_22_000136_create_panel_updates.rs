use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("panel_releases", |table| {
            table.id();
            table.boolean("check_daily").default(true);
            table.string("version").nullable();
            table.text("notes").nullable();
            table.timestamp("published_at").nullable();
            table.timestamp("checked_at").nullable();
            table.string("check_error").nullable();
            table.string("dismissed_version").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("panel_updates", |table| {
            table.id();
            table.foreign_id("user_id").nullable().constrained().null_on_delete();
            table.string("from_version");
            table.string("to_version");
            table.string("status");
            table.string("step").nullable();
            table.text("error").nullable();
            table.text("log").nullable();
            table.boolean("queues_paused").default(false);
            table.timestamp("started_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();
            table.index("user_id");
        })
        .await?;
    for statement in [
        "INSERT INTO panel_releases (created_at, updated_at) VALUES (now(), now())",
        "CREATE UNIQUE INDEX panel_releases_one_row ON panel_releases ((true))",
        "CREATE UNIQUE INDEX panel_updates_one_active ON panel_updates ((true)) WHERE status IN ('waiting', 'running')",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
