use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            // Such as `8.5`. Only Laravel PHP sites have one.
            table.string("php_version").length(8).nullable();
        })
        .await?;
    tx.schema()
        .create("site_php_changes", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("actor");
            table.string("from_version").length(8);
            table.string("to_version").length(8);
            table.string("state").length(16).default("queued");
            table.uuid("job_id").nullable();
            table.jsonb("log").default("[]");
            table.text("error").nullable();
            table.timestamp("sent_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.index(["site_id", "id"]);
        })
        .await?;
    // One change at a time, whatever two requests do at once.
    tx.query(
        "CREATE UNIQUE INDEX site_php_changes_one_per_site ON site_php_changes (site_id)
            WHERE state IN ('queued', 'running')",
    )
    .statement()
    .await?;
    Ok(())
}
