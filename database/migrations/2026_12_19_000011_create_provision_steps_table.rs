use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("servers", |table| {
            table.text("ssh_public_key").nullable();
            table.text("provision_error").nullable();
        })
        .await?;

    tx.schema()
        .create("provision_steps", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.small_integer("position");
            table.string("key").length(40);
            table.string("label");
            table.text("command");
            table.string("status").length(20).default("pending");
            table.text("output").default("");
            table.integer("duration_ms").nullable();
            table.timestamps();

            table.unique(["server_id", "position"]);
        })
        .await
}
