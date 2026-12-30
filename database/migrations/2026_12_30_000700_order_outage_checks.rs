use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("site_monitors", |table| {
            // When the last check that counted was asked.
            table.timestamp("checked_at").nullable();
        })
        .await?;
    tx.schema()
        .alter("outages", |table| {
            // The first good check after the last failed one, also when nobody checked for a while after it.
            table.timestamp("first_answer_at").nullable();
        })
        .await
}
