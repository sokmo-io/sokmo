use laravel::db::{self, Connection};

/// The new index, and what to run for it.
macro_rules! index {
    ($name:literal, $definition:literal) => {
        (
            $name,
            concat!("DROP INDEX CONCURRENTLY ", $name),
            concat!("CREATE INDEX CONCURRENTLY ", $name, " ON ", $definition),
        )
    };
}

pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    for sql in [
        // The default marks every old deploy as told, without writing each row again.
        "DO $$ BEGIN
            SET LOCAL lock_timeout = '5s';
            ALTER TABLE deployments ADD COLUMN IF NOT EXISTS told_at timestamp(6) DEFAULT now();
            ALTER TABLE deployments ALTER COLUMN told_at DROP DEFAULT;
         END $$",
        "DO $$ BEGIN
            SET LOCAL lock_timeout = '5s';
            ALTER TABLE backups
                ADD COLUMN IF NOT EXISTS job_ended_at timestamp(6),
                ADD COLUMN IF NOT EXISTS refused_since timestamp(6),
                ADD COLUMN IF NOT EXISTS worked_before integer NOT NULL DEFAULT 0;
         END $$",
        "DO $$ BEGIN
            SET LOCAL lock_timeout = '5s';
            ALTER TABLE site_password_changes ADD COLUMN IF NOT EXISTS to_tell boolean NOT NULL DEFAULT false;
         END $$",
        // On its own, so that nobody waits while it looks through the deploys.
        "UPDATE deployments SET told_at = NULL WHERE finished_at IS NULL AND told_at IS NOT NULL",
    ] {
        db.query(sql).statement().await?;
    }
    for (name, drop, create) in [
        index!("deployments_untold", "deployments (finished_at) WHERE told_at IS NULL"),
        // The last good backup is the one with the newest data, not the one that was done last.
        index!(
            "backups_newest_good_per_site",
            "backups (site_id, started_at DESC, id DESC) WHERE status = 'succeeded'"
        ),
    ] {
        // Resume an interrupted build without rebuilding completed indexes.
        let valid = db::query!(
            db,
            "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass({name})"
        )
        .scalar::<bool>()
        .await?;
        if valid == Some(false) {
            db.query(drop).statement().await?;
        }
        if valid != Some(true) {
            db.query(create).statement().await?;
        }
    }
    db.query("DROP INDEX CONCURRENTLY IF EXISTS backups_good_per_site")
        .statement()
        .await?;
    Ok(())
}
