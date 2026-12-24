use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("server_changes", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            // The number that the agent gave it. An answer that comes twice finds its row by it.
            table.big_integer("record");
            table.timestamp("happened_at");
            table.timestamp("checked_at");
            // `checked_at` as the server wrote it. Another one means that the record grew.
            table.big_integer("checked_by_server");
            table.boolean("restarted").default(false);
            table.boolean("automatic").default(false);
            table.jsonb("programs").default("[]");
            table.integer("more_programs").default(0);
            table.integer("sites").default(0);
            table.jsonb("stopped").default("[]");
            table.integer("more_stopped").default(0);
            table.jsonb("services").default("[]");
            // The sites that the panel's own checks found down next to it.
            table.jsonb("told_sites").default("[]");
            table.timestamp("told_at").nullable();
            table.timestamp("logged_at").nullable();
            table.timestamps();

            table.unique(["server_id", "record"]);
            table.index(["server_id", "happened_at"]);
        })
        .await?;
    // Every minute asks for the few that nobody was told about.
    tx.query(
        "CREATE INDEX server_changes_untold ON server_changes (checked_at)
         WHERE told_at IS NULL AND services <> '[]'::jsonb",
    )
    .statement()
    .await?;
    Ok(())
}
