use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.jsonb("aliases").default("[]");
            table.boolean("www_redirect").default(false);
            table.small_integer("workers").default(1);
            table.jsonb("queues").default("[]");
        })
        .await?;

    // Workers became instances of a template unit, `<slug>-worker@.service`.
    tx.query("UPDATE daemons SET unit_name = replace(unit_name, '-worker.service', '-worker@.service') WHERE kind = 'worker'")
        .statement()
        .await?;

    Ok(())
}
