use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_moves", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table
                .foreign_id("from_server_id")
                .nullable()
                .references("servers")
                .null_on_delete();
            table
                .foreign_id("to_server_id")
                .nullable()
                .references("servers")
                .null_on_delete();
            table.foreign_id("user_id").nullable().constrained().null_on_delete();
            table.string("state");
            table.timestamp("started_at");
            table.timestamp("finished_at").nullable();
            table.text("reason").nullable();
            table.timestamps();
            table.index(["site_id", "id"]);
            for column in ["team_id", "from_server_id", "to_server_id", "user_id"] {
                table.index([column]);
            }
        })
        .await?;
    tx.query("CREATE UNIQUE INDEX site_moves_open ON site_moves (site_id) WHERE state NOT IN ('done', 'called_off')")
        .statement()
        .await?;
    Ok(())
}
