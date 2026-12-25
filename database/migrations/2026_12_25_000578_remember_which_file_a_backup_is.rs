use laravel::db::Transaction;

/// Empty for the backups of today. A job reads the start of each file and fills it in, a restore does it for its own.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("backup_seals", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            // Only the number: the line stays when the backup is gone, because its file may have been copied.
            table.big_integer("backup_id").unique();
            table.char("seal").length(64).unique();
            table.timestamps();

            table.index("team_id");
        })
        .await
}
