use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            // A setup saved another address of the site's database, and the app has not started with it yet.
            table.boolean("database_address_new").default(false);
        })
        .await?;
    // An interrupted setup may already have changed the address of a running app.
    tx.query(
        "UPDATE sites SET database_address_new = true
         WHERE database_login_unsure
           AND (current_release_id IS NOT NULL OR running_release IS NOT NULL OR status = 'down')",
    )
    .statement()
    .await?;
    Ok(())
}
