use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("status_pages", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.string("name").length(80);
            table.string("slug").length(64).unique();
            table.boolean("published").default(false);
            table.boolean("indexable").default(false);
            table.timestamps();

            table.index("team_id");
        })
        .await?;
    tx.schema()
        .create("status_page_sites", |table| {
            table.id();
            table.foreign_id("status_page_id").constrained().cascade_on_delete();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("public_name").length(60);
            table.boolean("show_domain").default(false);
            table.integer("position");
            table.timestamps();

            table.unique(["status_page_id", "site_id"]);
            table.index("site_id");
        })
        .await?;
    tx.schema()
        .create("site_incidents", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("title").length(120).nullable();
            table.boolean("automatic").default(false);
            table.timestamp("started_at");
            table.timestamp("last_failed_at").nullable();
            table.timestamp("ended_at").nullable();
            table.timestamps();

            table.index(["site_id", "started_at"]);
        })
        .await?;
    tx.schema()
        .create("incident_notes", |table| {
            table.id();
            table
                .foreign_id("incident_id")
                .references("site_incidents")
                .cascade_on_delete();
            table.string("state").length(20);
            table.text("body");
            table.string("author_name");
            table.timestamps();

            table.index("incident_id");
        })
        .await?;
    for statement in [
        "ALTER TABLE status_pages ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE",
        "ALTER TABLE site_incidents ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE",
        "ALTER TABLE incident_notes ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE",
    ] {
        tx.query(statement).statement().await?;
    }
    tx.query(
        "CREATE UNIQUE INDEX site_incidents_open_automatic ON site_incidents (site_id)
         WHERE automatic AND ended_at IS NULL",
    )
    .statement()
    .await?;
    // Sites that are down during the update keep the time they went down.
    tx.query(
        "INSERT INTO site_incidents (site_id, automatic, started_at, last_failed_at, created_at, updated_at)
         SELECT m.site_id, true, coalesce(m.failing_since, m.down_since),
            coalesce(
                (SELECT max(h.checked_at) FROM health_checks h WHERE h.site_id = m.site_id AND h.status_code <> 200),
                m.down_since
            ),
            m.updated_at, m.updated_at
         FROM site_monitors m WHERE m.down_since IS NOT NULL",
    )
    .statement()
    .await?;
    Ok(())
}
