use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("outages", |table| {
            // The good checks in a row since its last failed one: the first, the last, and how many.
            table.timestamp("answers_since").nullable();
            table.timestamp("answered_at").nullable();
            table.integer("good_checks").default(0);
            // How often it went away in this outage.
            table.integer("times").default(1);
        })
        .await
}
