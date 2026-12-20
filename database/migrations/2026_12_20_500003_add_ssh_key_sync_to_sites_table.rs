use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            // Raised on every grant or revoke. The server is in step when it has the list of
            // version `ssh_keys_synced_version`; the panel retries until the two match.
            table.big_integer("ssh_keys_version").default(0);
            table.big_integer("ssh_keys_synced_version").default(0);
            // Why the server could not be brought in step.
            table.text("ssh_keys_error").nullable();
        })
        .await
}
