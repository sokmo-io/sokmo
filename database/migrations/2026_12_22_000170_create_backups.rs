use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("backup_keys", |table| {
            table.id();
            table.foreign_id("team_id").unique().constrained().cascade_on_delete();
            table.string("public_key").length(80);
            // Encrypted with the panel's own key.
            table.text("private_key");
            table.timestamp("downloaded_at").nullable();
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("backups", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            // A backup outlives its site and server.
            table.foreign_id("site_id").nullable().constrained().null_on_delete();
            table.foreign_id("server_id").nullable().constrained().null_on_delete();
            table
                .foreign_id("storage_connection_id")
                .nullable()
                .constrained()
                .no_action_on_delete();
            table.string("kind").length(20);
            table.string("site_name");
            table.string("domain");
            table.string("database_name").length(63);
            table.string("actor");
            table.string("status").length(20);
            table.string("object_key").length(1024).nullable();
            table.string("public_key").length(80);
            table.uuid("job_id").nullable();
            table.integer("part_mib").nullable();
            table.text("upload_id").nullable();
            table.boolean("upload_open").default(false);
            table.timestamp("clean_up_at").nullable();
            table.small_integer("postgres_version").nullable();
            table.big_integer("bytes").nullable();
            table.text("error").nullable();
            table.timestamp("claimed_at").nullable();
            table.timestamp("started_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.index(["team_id", "id"]);
            table.index(["site_id", "id"]);
            table.index("server_id");
            table.index("storage_connection_id");
        })
        .await?;
    for statement in [
        "ALTER TABLE backups ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE",
        "CREATE UNIQUE INDEX backups_one_active_per_site ON backups (site_id) WHERE status IN ('queued', 'running')",
        "CREATE INDEX backups_unfinished ON backups (id) WHERE status IN ('queued', 'running') OR upload_open",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
