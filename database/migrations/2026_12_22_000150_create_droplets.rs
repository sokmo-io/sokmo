use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("digitalocean_accounts", |table| {
            table.id();
            table.foreign_id("team_id").unique().constrained().cascade_on_delete();
            // The API token, encrypted.
            table.text("token");
            table.timestamp("token_changed_at");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("droplets", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.foreign_id("server_id").unique().constrained().cascade_on_delete();
            table.foreign_id("user_id").nullable().constrained().null_on_delete();
            // One per opened form, so a second press finds the first one's droplet.
            table.uuid("attempt");
            table.string("state").length(20).default("queued");
            table.string("problem").length(20).nullable();
            table.string("detail").nullable();
            table.string("region").length(40);
            table.string("region_name").length(100);
            table.string("size").length(100);
            table.string("image").length(100);
            table.string("price_monthly").length(30);
            table.boolean("maybe_created").default(false);
            table.big_integer("droplet_id").nullable();
            table.string("ip_address").length(45).nullable();
            table.timestamp("sent_at").nullable();
            table.timestamp("active_at").nullable();
            table.timestamp("claimed_until").nullable();
            table.timestamps();

            table.unique(["team_id", "attempt"]);
            table.index("state");
            table.index("user_id");
        })
        .await?;
    // Also the droplet's tag at DigitalOcean.
    tx.query("ALTER TABLE droplets ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE")
        .statement()
        .await?;
    Ok(())
}
