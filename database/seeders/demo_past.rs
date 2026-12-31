//! The example team with a past, for a demo that somebody looks around in (`SOKMO_DEMO`).

use laravel::crypt;
use laravel::db::{AssertSqlSafe, seeder};
use laravel::model::update;

use crate::actions::backup_keys;
use crate::models::{Server, Site, Team, User};

const PAST: &str = include_str!("demo_past.sql");

/// Only for an empty panel: it adds to every team and site there is.
#[seeder]
pub async fn demo_past() -> laravel::Result<()> {
    if User::query().exists().await? {
        return Err(laravel::Error::msg(
            "The demo needs an empty panel, and this one has people.",
        ));
    }
    super::demo().await?;
    let secret = |value: serde_json::Value| crypt::encrypt_string(&value.to_string());
    let channel = secret(serde_json::json!({"kind": "slack", "url": "https://hooks.example.com/on-call"}))?;
    let storage = secret(serde_json::json!({"access_key": "EXAMPLEKEY0123456789", "secret_key": "example"}))?;
    let sql = PAST
        .replace("{{agent}}", "0.21.0")
        .replace("{{channel}}", &channel)
        .replace("{{storage}}", &storage);
    laravel::db::transaction(async |tx| tx.query(AssertSqlSafe(sql.as_str())).unprepared().await).await?;
    // Sokmo names a database after the number of its site.
    for site in Site::query().get().await? {
        let (from, to) = (format!("://{}:", site.slug), format!("://site_{}:", site.id));
        let environment = site.environment.as_deref().unwrap().replace(&from, &to);
        let environment = environment.replace(
            &format!("127.0.0.1/{}", site.slug),
            &format!("127.0.0.1/site_{}", site.id),
        );
        update!(Site::query().filter(Site::id.eq(site.id)) { environment }).await?;
    }
    let owner = User::query().first_or_fail().await?;
    let team = Team::query().first_or_fail().await?;
    let (_, public_key) = backup_keys::download(&owner, &team).await?;
    backup_keys::saved(&team, &public_key).await?;
    for server in Server::query().get().await? {
        crate::actions::security::judge_again(&server).await?;
    }
    Ok(())
}
