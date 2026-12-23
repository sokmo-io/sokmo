use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_password_changes", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            // Encrypted, and gone when the change is over.
            table.text("password").nullable();
            table.string("state").length(16).default("queued");
            table.text("error").nullable();
            table.boolean("holds_site").default(true);
            table.uuid("claim_id").nullable();
            table.timestamp("seen_at").nullable();
            table.timestamp("told_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.index(["site_id", "id"]);
        })
        .await?;
    // Every minute asks for the few that are not over.
    tx.query("CREATE INDEX site_password_changes_open ON site_password_changes (id) WHERE finished_at IS NULL")
        .statement()
        .await?;
    Ok(())
}
