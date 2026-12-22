use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("panel_heartbeats", |table| {
            table.id();
            table.text("url").nullable();
            table.string("host").nullable();
            table.timestamp("last_ok_at").nullable();
            table.timestamp("failing_since").nullable();
            table.string("last_error").nullable();
            table.timestamps();
        })
        .await?;
    for statement in [
        "INSERT INTO panel_heartbeats (created_at, updated_at) VALUES (now(), now())",
        "CREATE UNIQUE INDEX panel_heartbeats_one_row ON panel_heartbeats ((true))",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
