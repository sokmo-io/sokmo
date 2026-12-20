use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // A person's SSH public keys. They follow the person across teams; a key reaches a server only
    // when an owner or admin grants it a site.
    tx.schema()
        .create("ssh_keys", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.string("name").length(100);
            // One line, `type base64 comment`, as parsed and normalised by the panel.
            table.text("public_key");
            // SHA256:..., as `ssh-keygen -l` prints it.
            table.string("fingerprint").length(64);
            table.timestamps();

            table.unique(["user_id", "fingerprint"]);
        })
        .await?;
    tx.query("ALTER TABLE ssh_keys ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7()")
        .statement()
        .await?;
    tx.query("ALTER TABLE ssh_keys ADD CONSTRAINT ssh_keys_public_id_unique UNIQUE (public_id)")
        .statement()
        .await?;

    // Which keys may log in as a site's user.
    tx.schema()
        .create("site_ssh_keys", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.foreign_id("ssh_key_id").constrained().cascade_on_delete();
            table.foreign_id("granted_by_id").nullable().references("users").null_on_delete();
            table.timestamps();

            table.unique(["site_id", "ssh_key_id"]);
            table.index("ssh_key_id");
        })
        .await
}
