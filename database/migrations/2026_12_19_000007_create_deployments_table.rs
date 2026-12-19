use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("deployments", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.foreign_id("release_id").constrained().cascade_on_delete();
            table.foreign_id("previous_release_id").nullable().references("releases").null_on_delete();
            table.string("trigger").length(10);
            table.string("actor");
            table.string("status").length(20).default("queued");
            table.timestamp("started_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.index(["site_id", "created_at"]);
            table.index(["team_id", "created_at"]);
            table.index("release_id");
        })
        .await?;

    tx.schema()
        .create("deployment_steps", |table| {
            table.id();
            table.foreign_id("deployment_id").constrained().cascade_on_delete();
            table.small_integer("position");
            table.string("key").length(40);
            table.string("label");
            table.text("command");
            table.string("status").length(20).default("pending");
            table.text("output").default("");
            table.integer("duration_ms").nullable();
            table.timestamps();

            table.unique(["deployment_id", "position"]);
        })
        .await
}
