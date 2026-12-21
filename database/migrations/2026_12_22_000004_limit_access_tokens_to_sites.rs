use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("access_tokens", |table| {
            table.boolean("limited_to_sites").default(false);
        })
        .await?;
    tx.schema()
        .create("access_token_site", |table| {
            table.foreign_id("access_token_id").constrained().cascade_on_delete();
            table.foreign_id("site_id").constrained().cascade_on_delete();

            table.unique(["access_token_id", "site_id"]);
            table.index("site_id");
        })
        .await
}
