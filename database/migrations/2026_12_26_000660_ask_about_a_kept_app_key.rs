use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            // Since when somebody has to decide about the key that was left out.
            table.timestamp("app_key_kept_at").nullable();
            // Which keys on the server a person gave up, as hashes. Nobody was asked before this column.
            table.text("app_key_replaces").nullable();
            // Which state of the key a question was about. It says nothing about the key itself.
            table.uuid("app_key_revision").nullable();
        })
        .await
}
