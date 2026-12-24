use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("database_monitors", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.string("kind").length(16);
            table.integer("consecutive_failures").default(0);
            table.timestamp("failing_since");
            table.timestamp("checked_at");
            // When it counted as stopped.
            table.timestamp("down_since").nullable();
            // What systemd says about it.
            table.string("unit_state").length(16).nullable();
            table.timestamps();

            table.unique(["server_id", "kind"]);
        })
        .await?;
    for statement in [
        // An outage of a server can be about one of its database programs.
        "ALTER TABLE outages ADD COLUMN database_kind varchar(16)",
        "ALTER TABLE outages ADD CONSTRAINT outages_database_on_server
            CHECK (database_kind IS NULL OR server_id IS NOT NULL)",
        "DROP INDEX outages_open_server",
        "CREATE UNIQUE INDEX outages_open_server ON outages (server_id)
            WHERE ended_at IS NULL AND server_id IS NOT NULL AND database_kind IS NULL",
        "CREATE UNIQUE INDEX outages_open_database ON outages (server_id, database_kind)
            WHERE ended_at IS NULL AND database_kind IS NOT NULL",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
