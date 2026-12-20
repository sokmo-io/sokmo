use laravel::db::Transaction;

/// The Unix account the panel logs in as is now `sokmo`, and the root program it calls is
/// `sokmo-agent` (it was `sokmo-helper`), so the columns about that program say `agent`.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for statement in [
        "ALTER TABLE servers DROP CONSTRAINT IF EXISTS servers_ssh_user_check",
        "UPDATE servers SET ssh_user = 'sokmo' WHERE ssh_user = 'sokmo-agent'",
        "ALTER TABLE servers ADD CONSTRAINT servers_ssh_user_check CHECK (ssh_user IN ('root', 'sokmo'))",
        "ALTER TABLE servers RENAME COLUMN helper_version TO agent_version",
        "ALTER TABLE servers RENAME COLUMN helper_update_tried_at TO agent_update_tried_at",
        "ALTER TABLE servers RENAME COLUMN helper_error TO agent_update_error",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
