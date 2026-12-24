use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // A SQLite database is a file in the site's own folder: `database` is 'file' then, and no server has it.
    tx.query("ALTER TABLE sites DROP CONSTRAINT sites_database_kind_known")
        .statement()
        .await?;
    tx.query(
        "ALTER TABLE sites
            ADD CONSTRAINT sites_database_kind_known
                CHECK (database_kind IN ('postgresql', 'mysql', 'mariadb', 'sqlite')),
            ADD CONSTRAINT sites_database_file_is_sqlite
                CHECK ((database = 'file') = (database_kind = 'sqlite') AND (database <> 'file' OR database_server_id IS NULL))",
    )
    .statement()
    .await?;
    Ok(())
}
