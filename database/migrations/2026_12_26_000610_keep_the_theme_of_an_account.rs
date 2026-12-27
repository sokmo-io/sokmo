use laravel::db::Transaction;

/// The theme that a person chose, for all their devices. Nobody has a row at the start, so nobody's look changes.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("user_looks", |table| {
            // Not a column of `users`: that row is read with every request, and this is a few kilobytes.
            table.foreign_id("user_id").primary().constrained().cascade_on_delete();
            // Null after the account started over with another owner.
            table.jsonb("look").nullable();
            // Milliseconds, and always more than before: a browser takes the one with the higher number.
            table.big_integer("at");
        })
        .await
}
