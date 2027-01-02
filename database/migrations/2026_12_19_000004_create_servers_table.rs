use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("servers", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.string("name");
            // `table.ip_address` makes an `inet` column since Laravel for Rust 0.6. Older panels have text.
            table.string("ip_address").length(45);
            table.integer("ssh_port").default(22);
            table.string("provider").length(20);
            table.string("size_label").default("");
            table.string("status").length(20).default("provisioning");
            table.small_integer("provision_step").default(0);
            table.text("ssh_private_key").nullable();
            table.timestamps();

            table.index(["team_id", "name"]);
        })
        .await
}
