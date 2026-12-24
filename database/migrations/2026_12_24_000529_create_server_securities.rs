use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("server_securities", |table| {
            table.id();
            table.foreign_id("server_id").unique().constrained().cascade_on_delete();
            // What the server said last, and what the rules made of it.
            table.jsonb("facts").nullable();
            table.jsonb("checks").nullable();
            // Since when each thing is as it is, and when each key was used.
            table.jsonb("memory").default("{}");
            table.timestamp("requested_at").nullable();
            table.timestamp("asked_at").nullable();
            table.timestamp("looked_at").nullable();
            table.timestamp("certificates_at").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("security_acceptances", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            // The name stays when the person goes.
            table.foreign_id("user_id").nullable().constrained().null_on_delete();
            table.string("user_name");
            table.string("kind").length(40);
            // Which ones of that kind. Another one is something new to look at.
            table.jsonb("subjects");
            table.string("title");
            table.string("reason").length(300);
            table.timestamp("until");
            // The row stays, for the Diary names no details.
            table.timestamp("ended_at").nullable();
            table.timestamps();

            table.index("server_id");
            table.index("user_id");
        })
        .await?;
    tx.query("ALTER TABLE security_acceptances ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE")
        .statement()
        .await?;
    Ok(())
}
