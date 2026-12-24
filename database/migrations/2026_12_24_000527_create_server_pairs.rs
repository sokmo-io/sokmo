use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("server_pairs", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            // Whoever started it, or tried again last.
            table.foreign_id("user_id").nullable().constrained().null_on_delete();
            // One per opened form, so a second press finds the first one's servers.
            table.uuid("attempt");
            // A pair is two servers: without one of them there is none.
            table
                .foreign_id("app_server_id")
                .unique()
                .references("servers")
                .cascade_on_delete();
            table
                .foreign_id("database_server_id")
                .unique()
                .references("servers")
                .cascade_on_delete();
            table.string("database_kind").length(16);
            table.string("database_version").length(16);
            table.string("state").length(16).default("making");
            table.string("problem").length(16).nullable();
            table.text("detail").nullable();
            // Which way the app server reached the database server.
            table.string("network").length(16).nullable();
            // The way through the firewall that the test opened, until the server says it is closed.
            table.jsonb("opening").nullable();
            table.timestamp("tested_at").nullable();
            table.timestamp("claimed_until").nullable();
            table.timestamps();

            table.unique(["team_id", "attempt"]);
            table.index("user_id");
        })
        .await?;
    tx.query("ALTER TABLE server_pairs ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE")
        .statement()
        .await?;
    tx.schema()
        .alter("droplets", |table| {
            // The network that Sokmo asks for, and the one that DigitalOcean names afterwards.
            table.string("network_id").length(64).nullable();
            table.string("joined_network_id").length(64).nullable();
            table.timestamp("made_at").nullable();
        })
        .await
}
