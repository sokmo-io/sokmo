use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("servers", |table| {
            // Which list of Cloudflare's networks it got last.
            table.string("cloudflare_list").nullable();
        })
        .await?;
    tx.schema()
        .alter("sites", |table| {
            // How visitors arrive, and what the last look at each domain found in front of the server.
            table.jsonb("arrival").default("\"direct\"");
            table.boolean("arrival_reset").default(false);
            table.jsonb("behind").default("{}");
        })
        .await?;
    tx.schema()
        .create("cloudflare_lists", |table| {
            table.id();
            // Empty until a newer list came than the one in the panel itself.
            table.jsonb("networks").nullable();
            table.timestamp("checked_at").nullable();
            table.text("problem").nullable();
            table.timestamps();
        })
        .await?;
    for statement in [
        "INSERT INTO cloudflare_lists (created_at, updated_at) VALUES (now(), now())",
        "CREATE UNIQUE INDEX cloudflare_lists_one_row ON cloudflare_lists ((true))",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
