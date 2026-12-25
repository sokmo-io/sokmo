use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("server_tunings", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.string("direction").length(8);
            table.string("state").length(16).default("running");
            // Why it ended early, or why it waits.
            table.text("error").nullable();
            table.string("actor");
            table.uuid("claim_id").nullable();
            table.timestamp("seen_at").nullable();
            table.timestamp("waits_since").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.index(["server_id", "id"]);
        })
        .await?;
    tx.schema()
        .create("server_tuning_sites", |table| {
            table.id();
            table.foreign_id("tuning_id").references("server_tunings").cascade_on_delete();
            // The row stays when the site goes, and still says what happened.
            table.foreign_id("site_id").nullable().references("sites").null_on_delete();
            table.string("name");
            table.string("state").length(16).default("waiting");
            table.text("reason").nullable();
            table.boolean("holds_site").default(false);
            table.boolean("write_tried").default(false);
            table.timestamp("unanswered_at").nullable();
            table.boolean("to_tell").default(false);
            table.timestamp("told_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.index(["tuning_id", "id"]);
            table.index(["site_id", "id"]);
        })
        .await?;
    for statement in [
        // One run at a time on a server, whoever presses.
        "CREATE UNIQUE INDEX server_tunings_one_open ON server_tunings (server_id) WHERE finished_at IS NULL",
        "CREATE INDEX server_tuning_sites_to_tell ON server_tuning_sites (id) WHERE to_tell",
        "CREATE INDEX server_tuning_sites_held ON server_tuning_sites (site_id) WHERE holds_site",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
