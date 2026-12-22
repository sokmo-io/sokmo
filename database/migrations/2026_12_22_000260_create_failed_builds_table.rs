use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("failed_builds", |table| {
            table.id();
            // Only the newest one of a site counts, so a repeated webhook has no second row to make.
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.big_integer("github_run_id").unsigned();
            table.big_integer("github_run_attempt").unsigned();
            // As they were for this run: the site can be given another repository or branch later.
            table.string("repository");
            table.string("branch");
            table.string("sha").length(40);
            table.text("message");
            table.string("reason").length(20);
            table.timestamp("failed_at");
            table.timestamps();

            table.unique(["site_id"]);
        })
        .await
}
