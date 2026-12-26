use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("panel_releases", |table| {
            table.string("etag").nullable();
            // The newest version whose signed checksums were read, and the security fixes they name.
            table.string("signed_version").nullable();
            table.jsonb("security_fixes").default("[]");
            // The ones that the owners got a message about.
            table.jsonb("told_fixes").default("[]");
        })
        .await?;
    // A channel that hears when a site is down must hear when the panel itself has a security problem.
    tx.query(
        r#"UPDATE notification_channels SET events = events || '["panel_security"]'
           WHERE events @> '["site_down"]'"#,
    )
    .statement()
    .await?;
    Ok(())
}
