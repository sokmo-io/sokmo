use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("deployment_changes", |table| {
            table.id();
            table
                .foreign_id("deployment_id")
                .unique()
                .constrained()
                .cascade_on_delete();
            table.string("source").length(16);
            table.jsonb("commits");
            // How many there are, also when GitHub sends only the newest.
            table.integer("total").nullable();
            table.jsonb("files").nullable();
            table.jsonb("settings");
            table.timestamps();
        })
        .await?;
    Ok(())
}
