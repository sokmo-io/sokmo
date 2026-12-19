use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("releases", |table| {
            table.big_integer("github_installation_id").nullable();
            table.big_integer("github_run_id").nullable();
            table.big_integer("github_artifact_id").nullable();
        })
        .await
}
