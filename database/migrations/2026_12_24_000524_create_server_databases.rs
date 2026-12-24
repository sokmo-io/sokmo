use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // The programs beside the server's PostgreSQL, whose version stays in servers.postgres_version.
    tx.schema()
        .create("server_databases", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.string("kind").length(16);
            table.string("version").length(16);
            table.string("state").length(16).default("installing");
            table.text("error").nullable();
            table.boolean("restart_pending").default(false);
            table.string("actor");
            table.uuid("job_id").nullable();
            table.jsonb("log").default("[]");
            table.integer("output_seen").nullable();
            table.timestamp("sent_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            // One row for a server, so it can never have both MySQL and MariaDB: they use the same
            // folder, port and package names.
            table.unique(["server_id"]);
        })
        .await?;
    tx.query(
        "ALTER TABLE server_databases
            ADD CONSTRAINT server_databases_kind_known CHECK (kind IN ('mysql', 'mariadb')),
            ADD CONSTRAINT server_databases_state_known CHECK (state IN ('installing', 'ready', 'failed'))",
    )
    .statement()
    .await?;
    tx.schema()
        .create("server_database_reports", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.jsonb("programs");
            table.timestamp("answered_at");
            table.timestamps();

            table.unique(["server_id"]);
        })
        .await
}
