use laravel::db::Transaction;

/// Logins of removed sites that their database server has not closed yet.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("open_database_logins", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            // The database server. Without it nobody can close them.
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.string("domain");
            // The name, the site that owned it, and the program.
            table.jsonb("database");
            table.integer("tries").default(0);
            table.timestamp("next_try_at");
            table.timestamps();

            table.index("team_id");
            table.index("server_id");
            table.index("next_try_at");
        })
        .await
}
