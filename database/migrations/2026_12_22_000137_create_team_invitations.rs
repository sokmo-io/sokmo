use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE team_user ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE")
        .statement()
        .await?;
    tx.schema()
        .alter("team_user", |table| {
            table.timestamp("last_active_at").nullable();
        })
        .await?;
    tx.schema()
        .create("team_invitations", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table
                .foreign_id("invited_by_id")
                .references("users")
                .cascade_on_delete();
            table.string("email");
            table.string("role").length(20);
            table.string("token_hash").length(64).unique();
            table.timestamp("expires_at");
            table.timestamps();

            table.unique(["team_id", "email"]);
            table.index("invited_by_id");
        })
        .await?;
    tx.query("ALTER TABLE team_invitations ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE")
        .statement()
        .await?;
    Ok(())
}
