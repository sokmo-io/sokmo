use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("servers", |table| {
            table.boolean("reboot_window").default(false);
            table.boolean("postgres_restart_pending").default(false);
        })
        .await?;
    tx.query(
        "UPDATE daemons SET unit_name = replace(daemons.unit_name, '/etc/cron.d/sokmo-', '') || '-scheduler.timer'
         FROM sites JOIN servers ON servers.id = sites.server_id
         WHERE daemons.site_id = sites.id AND servers.ssh_user = 'sokmo'
           AND daemons.kind = 'scheduler' AND daemons.unit_name LIKE '/etc/cron.d/sokmo-%'",
    )
    .statement()
    .await?;
    Ok(())
}
