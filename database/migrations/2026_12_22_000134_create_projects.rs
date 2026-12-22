use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("projects", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.string("name").length(60);
            table.timestamps();
            table.unique(["team_id", "id"]);
        })
        .await?;

    for statement in [
        "ALTER TABLE projects ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE,
            ADD CHECK (name = btrim(name) AND name <> '')",
        "CREATE UNIQUE INDEX projects_team_name ON projects (team_id, lower(name))",
        "CREATE FUNCTION sokmo_default_project() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
            INSERT INTO projects (team_id, name, created_at, updated_at) VALUES (NEW.id, 'Default', now(), now());
            RETURN NEW;
         END; $$",
        "CREATE TRIGGER default_project AFTER INSERT ON teams FOR EACH ROW EXECUTE FUNCTION sokmo_default_project()",
        "INSERT INTO projects (team_id, name, created_at, updated_at) SELECT id, 'Default', now(), now() FROM teams",
        "ALTER TABLE servers ADD COLUMN project_id bigint",
        "UPDATE servers SET project_id = projects.id FROM projects WHERE projects.team_id = servers.team_id",
        "ALTER TABLE servers ALTER COLUMN project_id SET NOT NULL,
            ADD FOREIGN KEY (team_id, project_id) REFERENCES projects(team_id, id) ON DELETE RESTRICT",
        "CREATE INDEX servers_project ON servers (project_id)",
        "ALTER TABLE users ADD COLUMN current_project_id bigint REFERENCES projects(id) ON DELETE SET NULL",
        "CREATE INDEX users_current_project ON users (current_project_id)",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
