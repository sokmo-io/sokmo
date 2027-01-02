use laravel::db::{self, Connection};

pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    // Keep the number after deletion. Only a change written by an older panel has no number.
    db.query(
        "DO $$ BEGIN
            SET LOCAL lock_timeout = '5s';
            ALTER TABLE site_php_changes ADD COLUMN IF NOT EXISTS server_id bigint;
         END $$",
    )
    .statement()
    .await?;

    // Sites cannot move yet. Commit each batch separately, including on a restart.
    let mut after = 0_i64;
    while let Some(last) = db::query!(
        db,
        "WITH batch AS (
            SELECT id FROM site_php_changes WHERE id > {after} AND server_id IS NULL ORDER BY id LIMIT 1000
         ), filled AS (
            UPDATE site_php_changes AS c SET server_id = s.server_id
            FROM batch, sites AS s
            WHERE c.id = batch.id AND c.site_id = s.id AND c.server_id IS NULL
            RETURNING c.id
         )
         SELECT id FROM batch ORDER BY id DESC LIMIT 1"
    )
    .scalar::<i64>()
    .await?
    {
        after = last;
    }
    Ok(())
}
