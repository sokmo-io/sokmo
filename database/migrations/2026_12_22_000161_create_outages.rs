use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("outages", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.foreign_id("site_id").nullable().constrained().cascade_on_delete();
            table.foreign_id("server_id").nullable().constrained().cascade_on_delete();
            table.timestamp("started_at");
            table.timestamp("last_failed_at");
            table.timestamp("ended_at").nullable();
            table.timestamp("reacted_at").nullable();
            table
                .foreign_id("reacted_by_id")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamps();

            table.index(["team_id", "started_at"]);
            table.index("site_id");
            table.index("server_id");
            table.index("reacted_by_id");
        })
        .await?;
    tx.schema()
        .create("outage_escalations", |table| {
            table.id();
            table.foreign_id("outage_id").constrained().cascade_on_delete();
            table
                .foreign_id("channel_id")
                .references("notification_channels")
                .cascade_on_delete();
            table.timestamps();

            table.unique(["outage_id", "channel_id"]);
            table.index("channel_id");
        })
        .await?;
    for statement in [
        "ALTER TABLE outages ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE",
        "ALTER TABLE outages ADD CONSTRAINT outages_one_subject CHECK (num_nonnulls(site_id, server_id) = 1)",
        "CREATE UNIQUE INDEX outages_open_site ON outages (site_id) WHERE ended_at IS NULL AND site_id IS NOT NULL",
        "CREATE UNIQUE INDEX outages_open_server ON outages (server_id) WHERE ended_at IS NULL AND server_id IS NOT NULL",
        // What is down during the update was already reported, so it gets its row too.
        "INSERT INTO outages (team_id, site_id, started_at, last_failed_at, created_at, updated_at)
         SELECT s.team_id, s.id, COALESCE(m.failing_since, m.down_since), m.updated_at, m.down_since, now()
         FROM site_monitors m JOIN sites s ON s.id = m.site_id
         WHERE m.down_since IS NOT NULL",
        "INSERT INTO outages (team_id, server_id, started_at, last_failed_at, created_at, updated_at)
         SELECT team_id, id, COALESCE(metrics_failed_at, down_alerted_at), down_alerted_at, down_alerted_at, now()
         FROM servers WHERE down_alerted_at IS NOT NULL",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
