use laravel::db::Connection;

pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    // Release the table lock before checking old rows. The old key already checked every server.
    db.query(
        "DO $$ BEGIN
            SET LOCAL lock_timeout = '5s';
            ALTER TABLE site_builds
                ALTER COLUMN server_id DROP NOT NULL,
                DROP CONSTRAINT site_builds_server_id_foreign,
                ADD CONSTRAINT site_builds_server_id_foreign FOREIGN KEY (server_id)
                    REFERENCES servers (id) ON DELETE SET NULL NOT VALID;
         END $$",
    )
    .statement()
    .await?;
    db.query("ALTER TABLE site_builds VALIDATE CONSTRAINT site_builds_server_id_foreign")
        .statement()
        .await?;
    Ok(())
}
