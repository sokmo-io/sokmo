use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("oauth_clients", |table| {
            table.id();
            table.text("client_id");
            table.unique("client_id");
            table.string("kind").length(4);
            table.string("name").length(100);
            table.jsonb("redirect_uris");
            table.timestamp("metadata_fetched_at").nullable();
            table.timestamp("expires_at").nullable();
            table.timestamp("last_used_at").nullable();
            table.timestamps();
            table.index(["kind", "created_at"]);
        })
        .await?;
    tx.schema()
        .create("oauth_grants", |table| {
            table.id();
            table
                .foreign_id("client_id")
                .references("oauth_clients")
                .restrict_on_delete();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.string("scope").length(10);
            table.text("resource");
            table.timestamp("last_used_at").nullable();
            table.timestamp("revoked_at").nullable();
            table.timestamps();
            table.index(["team_id", "revoked_at"]);
            table.index("client_id");
        })
        .await?;
    tx.query("ALTER TABLE oauth_grants ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE")
        .statement()
        .await?;
    tx.schema()
        .create("oauth_codes", |table| {
            table.id();
            table.string("hash").length(64);
            table.unique("hash");
            table
                .foreign_id("grant_id")
                .references("oauth_grants")
                .cascade_on_delete();
            table.text("redirect_uri");
            table.string("code_challenge").length(43);
            table.timestamp("expires_at");
            table.timestamp("used_at").nullable();
            table.index("expires_at");
            table.index("grant_id");
        })
        .await?;
    tx.schema()
        .create("oauth_tokens", |table| {
            table.id();
            table.string("hash").length(64);
            table.unique("hash");
            table
                .foreign_id("grant_id")
                .references("oauth_grants")
                .cascade_on_delete();
            table.string("kind").length(7);
            table.timestamp("expires_at");
            table.timestamp("revoked_at").nullable();
            table
                .foreign_id("replaced_by")
                .nullable()
                .references("oauth_tokens")
                .null_on_delete();
            table.index("expires_at");
            table.index("grant_id");
        })
        .await
}
