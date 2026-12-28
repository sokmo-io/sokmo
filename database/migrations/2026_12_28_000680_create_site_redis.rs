use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_redis", |table| {
            table.id();
            table.foreign_id("site_id").unique().constrained().cascade_on_delete();
            // In MiB.
            table.integer("limit_mb");
            // Until the server says what it has, after a change without an answer.
            table.boolean("unsure").default(false);
            // Nothing until the server has it.
            table.string("version").length(40).nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("site_redis_changes", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("actor");
            table.string("kind").length(16);
            table.integer("limit_mb").nullable();
            // Where the site keeps its cache, queue and sessions afterwards.
            table.jsonb("places");
            // The settings of a person that the new ones replace.
            table.jsonb("replaces");
            table.string("step").length(16);
            table.string("state").length(16).default("queued");
            // Both are saved before anything is sent.
            table.uuid("job_id").nullable();
            table.timestamp("sent_at").nullable();
            table.uuid("environment_id").nullable();
            // The settings that it wrote, for the page. A secret is never in here.
            table.jsonb("wrote").default("[]");
            // Encrypted, and gone when the change is over.
            table.text("before").nullable();
            table.boolean("was_up").default(false);
            table.text("error").nullable();
            table.text("note").nullable();
            table.string("note_about").length(16).nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.index(["site_id", "id"]);
        })
        .await?;
    // Every minute asks for the few that are not over, and a site has one of them at most.
    tx.query("CREATE UNIQUE INDEX site_redis_changes_open ON site_redis_changes (site_id) WHERE finished_at IS NULL")
        .statement()
        .await?;
    Ok(())
}
