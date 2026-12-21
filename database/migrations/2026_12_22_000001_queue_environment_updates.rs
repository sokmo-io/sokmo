use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            table.uuid("environment_id").nullable();
            table.timestamp("environment_pending_at").nullable();
            table.boolean("environment_claimed").default(false);
            table.boolean("environment_restart").default(false);
            table.text("environment_error").nullable();
            table.jsonb("environment_changes").default("[]");
            table.text("pending_database_url").nullable();
            table.index(["environment_pending_at"]);
        })
        .await
}
