use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for statement in [
        "SET LOCAL lock_timeout = '5s'",
        "ALTER TABLE sites ADD COLUMN project_id bigint",
        "UPDATE sites SET project_id = servers.project_id FROM servers WHERE servers.id = sites.server_id",
        "ALTER TABLE sites ALTER COLUMN project_id SET NOT NULL,
            ADD FOREIGN KEY (team_id, project_id) REFERENCES projects(team_id, id) ON DELETE RESTRICT",
        "CREATE INDEX sites_project ON sites (project_id)",
        "ALTER TABLE users DROP COLUMN current_project_id",
        "ALTER TABLE team_user ADD COLUMN projects_hint_hidden_at timestamp",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
