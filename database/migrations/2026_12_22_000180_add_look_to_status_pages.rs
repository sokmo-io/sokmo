use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("status_pages", |table| {
            table.string("layout").length(20).default("classic");
            table.string("theme").length(20).default("system");
            table.string("accent").length(7).nullable();
            table.string("intro").length(200).nullable();
            table.jsonb("links").default("[]");
            table.boolean("show_bars").default(true);
            table.boolean("show_uptime").default(true);
            table.boolean("show_past_incidents").default(true);
        })
        .await?;
    tx.schema()
        .alter("status_page_sites", |table| {
            table.string("group_name").length(40).nullable();
        })
        .await
}
