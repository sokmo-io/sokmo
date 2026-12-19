use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("sites", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.foreign_id("server_id").constrained().restrict_on_delete();
            table.string("domain").unique();
            table.string("repository");
            table.string("branch").default("main");
            table.string("runtime").length(10);
            table.string("binary_name");
            table.integer("port");
            table.foreign_id("current_release_id").nullable();
            table.string("health_path").default("/up");
            table.string("status").length(20).default("waiting");
            table.text("environment").nullable();
            table.timestamps();

            table.index(["team_id", "domain"]);
            table.index("server_id");
            table.unique(["server_id", "port"]);
        })
        .await
}
