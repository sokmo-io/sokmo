use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // The nightly copy of the panel's own database. Its one row comes when the owner turns it on.
    tx.schema()
        .create("panel_copy_plans", |table| {
            table.id();
            table
                .foreign_id("storage_connection_id")
                .nullable()
                .constrained()
                .null_on_delete();
            table.string("public_key").length(80);
            // Encrypted with the panel's own key.
            table.text("private_key");
            table.timestamp("downloaded_at").nullable();
            // Fingerprints of what that file depends on: the panel's keys, and the place of the copies.
            table.string("file_keys").length(64).nullable();
            table.string("file_place").length(64).nullable();
            table.string("time_zone").length(64);
            table.timestamp("turned_on_at");
            table.string("turned_on_by");
            table.timestamp("next_run_at");
            table.timestamp("failing_since").nullable();
            table.timestamp("failed_told_at").nullable();
            table.timestamp("missing_told_at").nullable();
            table.timestamp("recovered_told_at").nullable();
            table.timestamps();

            table.index("storage_connection_id");
        })
        .await?;
    tx.schema()
        .create("panel_copies", |table| {
            table.id();
            table
                .foreign_id("storage_connection_id")
                .nullable()
                .constrained()
                .no_action_on_delete();
            table.string("trigger").length(20);
            table.string("actor");
            table.small_integer("attempt").default(1);
            table.string("status").length(20);
            table.string("release").length(64);
            table.string("object_key").length(1024).nullable();
            table.text("upload_id").nullable();
            table.boolean("upload_open").default(false);
            table.big_integer("bytes").nullable();
            table.string("sha256").length(64).nullable();
            table.text("error").nullable();
            table.timestamp("start_after").nullable();
            table.timestamp("seen_at").nullable();
            table.timestamp("started_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamp("clean_up_at").nullable();
            table.timestamp("deletion_sent_at").nullable();
            table.timestamps();

            table.index("storage_connection_id");
        })
        .await?;
    for statement in [
        "ALTER TABLE panel_copy_plans ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE",
        "CREATE UNIQUE INDEX panel_copy_plans_only_one ON panel_copy_plans ((true))",
        "ALTER TABLE panel_copies ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE",
        "CREATE UNIQUE INDEX panel_copies_one_active ON panel_copies ((true)) WHERE status IN ('queued', 'running')",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
