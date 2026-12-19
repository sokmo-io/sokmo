use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("github_apps", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.big_integer("app_id");
            table.string("slug").nullable();
            table.string("name");
            table.string("client_id").nullable();
            table.string("html_url");
            table.text("client_secret");
            table.text("webhook_secret");
            table.text("private_key");
            table.big_integer("installation_id").nullable();
            table.timestamps();

            table.unique("team_id");
        })
        .await?;

    tx.schema()
        .create("github_deliveries", |table| {
            table.id();
            table.string("delivery_id").length(100).unique();
            table.string("event").length(64);
            table.timestamps();
        })
        .await
}
