use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("releases", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("sha").length(40);
            table.text("message");
            table.big_integer("artifact_size_bytes").nullable();
            table.string("path");
            table.timestamps();

            table.unique(["site_id", "sha"]);
            table.index(["site_id", "created_at"]);
        })
        .await?;

    tx.schema()
        .alter("sites", |table| {
            table.foreign(["current_release_id"]).references("releases", ["id"]).null_on_delete();
        })
        .await
}
