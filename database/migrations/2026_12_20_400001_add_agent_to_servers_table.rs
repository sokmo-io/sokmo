use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(concat!(
        "ALTER TABLE servers ",
        "ADD COLUMN ssh_user text NOT NULL DEFAULT 'root' CHECK (ssh_user IN ('root', 'sokmo-agent')), ",
        "ADD COLUMN agent_private_key text, ",
        "ADD COLUMN agent_error text, ",
        "ADD COLUMN switching_agent boolean NOT NULL DEFAULT false"
    )).statement().await?;
    Ok(())
}
