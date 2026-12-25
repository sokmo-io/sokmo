//! A team as large as a real one, to look at every page with: 20 servers and 400 sites in five projects.

use laravel::crypt;
use laravel::db::{self, AssertSqlSafe, seeder};

use crate::actions::{backup_keys, security};
use crate::models::{Server, Team, User};

const FLEET: &str = include_str!("fleet.sql");
const LONG_HISTORY: &str = include_str!("long_history.sql");
/// With 400 sites: a million deploys.
const OLD_FLEET_ROWS: usize = 2_500;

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

/// The same team after a year of hard work, to see that no page got slower. Takes about a minute and 2 GB.
#[seeder]
pub async fn old_fleet() -> laravel::Result<()> {
    fleet().await?;
    add_history(OLD_FLEET_ROWS).await
}

/// `each` releases, deploys, backups and entries in the Diary for every site there is.
pub async fn add_history(each: usize) -> laravel::Result<()> {
    let sql = LONG_HISTORY.replace("HISTORY", &each.to_string());
    insert(&sql).await
}

/// The limit of a question is for a page, and these rows take longer on a busy machine. A test asks its pages in the
/// same transaction, so the limit comes back.
async fn insert(sql: &str) -> laravel::Result<()> {
    db::transaction(async |tx| {
        let limit = tx
            .query("SELECT current_setting('statement_timeout')")
            .scalar::<String>()
            .await?;
        tx.query("SET LOCAL statement_timeout = '10min'").statement().await?;
        tx.query(AssertSqlSafe(sql)).unprepared().await?;
        tx.query("SELECT set_config('statement_timeout', $1, true)")
            .bind(limit.unwrap_or_default())
            .statement()
            .await
    })
    .await?;
    Ok(())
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
    insert(&sql).await?;
    let team = Team::query().filter(Team::name.eq("Acme")).first_or_fail().await?;
    backup_keys::download(&owner, &team).await?;
    for server in Server::query().filter(Server::team_id.eq(team.id)).get().await? {
        security::judge_again(&server).await?;
    }
    Ok(())
}
