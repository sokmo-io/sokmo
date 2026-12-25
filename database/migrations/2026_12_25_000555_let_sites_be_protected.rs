use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            table.string("protection_mode").default("off");
            // What somebody chose. Empty is Sokmo's own start.
            table.jsonb("protection").default("{}");
            // Since when it has this mode. Empty until somebody chose one.
            table.timestamp("protection_since").nullable();
            table.timestamp("protection_watch_ends_at").nullable();
            // What its server took last.
            table.jsonb("protection_sent").nullable();
            // Something is on its way there, or was lost there: what it has now is not known.
            table.boolean("protection_unsure").default(false);
            // Since when the server refuses, for the pages and for each limit.
            table.jsonb("protection_refuses").default("{}");
            // What the code of the live release has, with the release it was read from.
            table.jsonb("protection_code").nullable();
            table.timestamp("protection_counted_at").nullable();
            // Why a person has to look, noticed when the numbers come in, so that no page works it out.
            table.string("protection_needs").nullable();
            table.jsonb("protection_alert").nullable();
        })
        .await?;
    tx.schema()
        .create("site_protection_allowances", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("what");
            table.string("value");
            // The check that lets it through.
            table.string("check_name");
            table.string("by_name");
            table.timestamps();

            table.unique(["site_id", "what", "value", "check_name"]);
        })
        .await?;
    tx.query("ALTER TABLE site_protection_allowances ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE")
        .statement()
        .await?;
    // Numbers for each hour, and never an address.
    tx.schema()
        .create("site_protection_days", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.date("day");
            table.jsonb("hours");
            table.timestamps();

            table.unique(["site_id", "day"]);
            table.index(["day"]);
        })
        .await?;
    // A channel that hears when a site is down must hear when a limit refuses far more than usual.
    tx.query(
        r#"UPDATE notification_channels SET events = events || '["site_protection"]'
           WHERE events @> '["site_down"]'"#,
    )
    .statement()
    .await?;
    Ok(())
}
