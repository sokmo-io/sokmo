use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("status_pages", |table| {
            // The panel serves a host name once, so the index covers every team.
            table.string("domain").length(253).nullable().unique();
            table.string("domain_state").default("waiting");
            table.jsonb("domain_addresses").default("[]");
            table.timestamp("domain_set_at").nullable();
            table.timestamp("domain_checked_at").nullable();
            table.timestamp("domain_https_since").nullable();
            table.timestamp("domain_live_at").nullable();
        })
        .await
}
