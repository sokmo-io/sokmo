use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            // Every site of today goes on with GitHub Actions.
            table.string("builds_on").length(8).default("github");
            // Encrypted, like the sign-in for private packages.
            table.text("build_commands").nullable();
            table.integer("build_memory_mib").nullable();
            table.text("composer_auth").nullable();
            // The newest push that no build has begun with.
            table.jsonb("next_push").nullable();
            table.big_integer("pushed_at").nullable();
            table.timestamp("head_read_at").nullable();
        })
        .await?;
    tx.schema()
        .alter("releases", |table| {
            table.boolean("built_here").default(false);
            table.boolean("outdated").default(false);
        })
        .await?;
    tx.schema()
        .alter("deployments", |table| {
            table.boolean("build_stopped").default(false);
            // The commands of the site when the deploy was queued.
            table.text("build_commands").nullable();
            // When its worker took it. A build before that counts in `started_at`.
            table.timestamp("claimed_at").nullable();
        })
        .await?;
    tx.schema()
        .create("site_builds", |table| {
            table.id();
            table.foreign_id("deployment_id").constrained().cascade_on_delete();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.string("state").length(8).default("waiting");
            table.integer("memory_mib");
            table.integer("peak_mib").nullable();
            table.jsonb("problem").nullable();
            table.string("stopped_by").nullable();
            // The job on the server. Saved before it is sent, so a lost connection never loses it.
            table.uuid("job_id").nullable();
            table.timestamp("sent_at").nullable();
            table.timestamp("silent_since").nullable();
            table.big_integer("log_next").default(0);
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.unique(["deployment_id"]);
            table.index(["site_id", "id"]);
            table.index(["server_id"]);
        })
        .await?;
    tx.schema()
        .create("server_composers", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.string("version").length(16);
            table.string("before").length(16).nullable();
            table.string("changing").length(8).nullable();
            table.timestamp("asked_at").nullable();
            table.uuid("job_id").nullable();
            table.timestamp("sent_at").nullable();
            table.timestamp("silent_since").nullable();
            table.text("error").nullable();
            table.timestamps();

            table.unique(["server_id"]);
        })
        .await?;
    for statement in [
        // The number in the folder's name is that of the build then. The next migration reads the releases.
        "ALTER TABLE releases DROP CONSTRAINT releases_build_matches_artifact",
        "ALTER TABLE releases ADD CONSTRAINT releases_build_matches_artifact
             CHECK (build_id IS NULL OR (build_id > 0 AND (built_here OR build_id IS NOT DISTINCT FROM github_artifact_id))) NOT VALID",
        // One build at a time on a server.
        "CREATE UNIQUE INDEX site_builds_one_running ON site_builds (server_id) WHERE state = 'running'",
        "CREATE INDEX site_builds_open ON site_builds (server_id, id) WHERE state IN ('waiting', 'running')",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}
