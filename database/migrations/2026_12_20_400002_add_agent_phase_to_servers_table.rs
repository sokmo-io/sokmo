use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE servers ADD COLUMN agent_phase text CHECK (agent_phase IN ('key_stored', 'bootstrapped', 'verified'))")
        .statement()
        .await?;
    Ok(())
}
