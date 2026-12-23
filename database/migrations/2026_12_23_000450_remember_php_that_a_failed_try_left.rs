use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("site_php_changes", |table| {
            table.boolean("brought").nullable();
            table.integer("output_seen").nullable();
            table.string("leftover").length(16).nullable();
            table.uuid("removal_job_id").nullable();
            table.timestamp("removal_sent_at").nullable();
            table.text("removal_error").nullable();
        })
        .await
}
