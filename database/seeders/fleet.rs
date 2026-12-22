//! A team as large as a real one, to look at every page with: 20 servers and 400 sites in five projects.

use laravel::crypt;
use laravel::db::{self, AssertSqlSafe, seeder};

use crate::actions::backup_keys;
use crate::models::{Team, User};

const FLEET: &str = include_str!("fleet.sql");

/// Adds the example team Acme and opens it for the first person of the panel. Only in a local environment.
#[seeder]
pub async fn fleet() -> laravel::Result<()> {
    if !laravel::config().app.env.is_local() {
        return Err(laravel::Error::msg("The example fleet is only for APP_ENV=local."));
    }
    if !User::query().exists().await? {
        super::demo().await?;
    }
    load().await
}

/// The rows themselves, without the check of the environment.
pub async fn load() -> laravel::Result<()> {
    if Team::query().filter(Team::name.eq("Acme")).exists().await? {
        return Err(laravel::Error::msg("There is a team named Acme already."));
    }
    let owner = User::query().order_by(User::id).first_or_fail().await?;
    let secret = |value: serde_json::Value| crypt::encrypt_string(&value.to_string());
    let channel = secret(serde_json::json!({"kind": "email", "address": "team@example.com"}))?;
    let storage = secret(serde_json::json!({"access_key": "EXAMPLEKEY0123456789", "secret_key": "example"}))?;
    let sql = FLEET
        .replace("{{owner}}", &owner.id.to_string())
        .replace("{{channel}}", &channel)
        .replace("{{storage}}", &storage);
    db::transaction(async |tx| tx.query(AssertSqlSafe(sql.as_str())).unprepared().await).await?;
    let team = Team::query().filter(Team::name.eq("Acme")).first_or_fail().await?;
    backup_keys::download(&owner, &team).await?;
    Ok(())
}
