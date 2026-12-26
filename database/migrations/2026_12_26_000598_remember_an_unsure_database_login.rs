use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            // A setup asked for the login of the database on another server, and did not end with it.
            table.boolean("database_login_unsure").default(false);
        })
        .await?;
    // Until now only the reason of the failed setup said so, and the page now has a line of its own for it.
    tx.query(
        "UPDATE sites SET database_login_unsure = true,
             setup_error = regexp_replace(setup_error,
                 ' The database on [^\n]* may still be open to this site\\. If you remove the site, Sokmo closes it\\.$', '')
         WHERE database_server_id IS NOT NULL AND setup_status = 'failed'
             AND setup_error LIKE '%may still be open to this site. If you remove the site, Sokmo closes it.'",
    )
    .statement()
    .await?;
    Ok(())
}
