use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("backup_restores", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            // A restore outlives its backup, its site and its server.
            table.foreign_id("backup_id").nullable().constrained().null_on_delete();
            table.foreign_id("site_id").nullable().constrained().null_on_delete();
            table.foreign_id("server_id").nullable().constrained().null_on_delete();
            table.string("site_name");
            table.string("domain");
            table.string("database_name").length(63);
            table.string("actor");
            table.string("status").length(20);
            table.timestamp("backup_at");
            table.big_integer("backup_bytes");
            table.string("restored_name").length(63);
            table.string("kept_name").length(63).nullable();
            table.uuid("job_id").nullable();
            table.jsonb("log").default("[]");
            table.big_integer("bytes").nullable();
            table.integer("tables").nullable();
            table.big_integer("rows").nullable();
            table.big_integer("restored_bytes").nullable();
            table.integer("live_tables").nullable();
            table.big_integer("live_bytes").nullable();
            table.text("error").nullable();
            table.timestamp("claimed_at").nullable();
            table.timestamp("sent_at").nullable();
            table.timestamp("ready_at").nullable();
            table.timestamp("switched_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.index(["team_id", "id"]);
            table.index(["site_id", "id"]);
            table.index("server_id");
            table.index("backup_id");
        })
        .await?;
    for statement in [
        "ALTER TABLE backup_restores ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE",
        "CREATE UNIQUE INDEX backup_restores_one_per_site ON backup_restores (site_id)
            WHERE status NOT IN ('removed', 'failed', 'stopped')",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
