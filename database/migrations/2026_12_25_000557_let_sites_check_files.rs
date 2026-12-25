use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            // PHP loads one file before each request, and the app has its own. The server says so.
            table.boolean("protection_own_prepend").default(false);
            // The server cannot keep the file that PHP loads, so PHP goes without it.
            table.boolean("protection_no_file").default(false);
        })
        .await
}
