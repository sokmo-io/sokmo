use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("releases", |table| {
            // The artifact zip's SHA-256 as GitHub recorded it, in lowercase hex. The deploy checks the
            // download against it. Empty for artifacts GitHub has no digest for.
            table.string("artifact_digest").nullable();
        })
        .await
}
