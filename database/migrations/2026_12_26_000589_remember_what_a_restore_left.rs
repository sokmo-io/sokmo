use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // A restore or a test that ended without a word of the server can have left its temporary database there.
    tx.schema()
        .create("restore_leftovers", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.foreign_id("site_id").nullable().constrained().null_on_delete();
            table.uuid("job_id").unique();
            table.string("database_name").length(63);
            table.string("owner").length(64);
            table.string("kind").length(16);
            table.string("reason").length(16).nullable();
            table.timestamp("next_try_at");
            table.timestamps();

            table.index("server_id");
            table.index("site_id");
        })
        .await?;
    // The job whose copy is removed because nobody heard how it ended, whether that waits for a newer agent, and
    // the job that gave a finished copy its name.
    tx.schema()
        .alter("backup_restores", |table| {
            table.uuid("made_by").nullable();
            table.boolean("waits_for_agent").default(false);
            table.uuid("copy_job").nullable();
        })
        .await?;
    // The copies of its database that a person saw before they deleted the site, and what is deleted already.
    tx.schema()
        .alter("sites", |table| {
            table.jsonb("drop_copies").nullable();
            table.jsonb("dropped_databases").nullable();
        })
        .await
}
