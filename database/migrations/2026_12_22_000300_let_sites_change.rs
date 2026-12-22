use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            table.jsonb("redirects").default("[]");
        })
        .await?;
    tx.schema()
        .alter("releases", |table| {
            // Empty when nobody knows it.
            table.string("branch").nullable();
        })
        .await?;
    // Until now a site could not change its branch.
    tx.query("UPDATE releases SET branch = sites.branch FROM sites WHERE sites.id = releases.site_id")
        .statement()
        .await?;
    tx.schema()
        .create("site_domain_changes", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("from_domain").length(253);
            table.string("to_domain").length(253);
            table.string("old_role").length(16);
            table.string("new_role").length(16);
            table.boolean("app_url").default(false);
            table.boolean("undo").default(false);
            table.string("state").length(16).default("queued");
            table.text("error").nullable();
            table.timestamps();

            table.index(["site_id", "id"]);
        })
        .await?;
    // The Diary finds a site by the domain it had.
    tx.query("CREATE INDEX site_domain_changes_from ON site_domain_changes (from_domain)")
        .statement()
        .await?;
    Ok(())
}
