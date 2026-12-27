//! A database for tests whose writes stay. It is built from nothing, so the test first asks PostgreSQL which one
//! it writes to.

use app::testing::{configure, configure_without_transaction};
use laravel::Application;
use laravel::config::database::Source;
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use url::Url;

/// The address of the test database, with `_{end}` after its name.
pub fn address(end: &str) -> Url {
    let usual = configure().create();
    let database = &usual.config().database;
    let Source::Url(url) = &database.connections[&database.default].source else {
        panic!("the test database has no URL");
    };
    let mut url = Url::parse(url).unwrap();
    let name = format!("{}_{end}", url.path());
    url.set_path(&name);
    // PostgreSQL takes this name and not the one in the path.
    let rest: Vec<_> = url
        .query_pairs()
        .into_owned()
        .filter(|(key, _)| key != "dbname")
        .collect();
    url.set_query(None);
    if !rest.is_empty() {
        url.query_pairs_mut().extend_pairs(rest);
    }
    url
}

/// Reads and writes at `url`, also when somebody has set `DB_WRITE_URL`.
pub fn app_at(url: &Url) -> ApplicationBuilder {
    configure_without_transaction().with_envs([("DATABASE_URL", url.as_str()), ("DB_WRITE_URL", url.as_str())])
}

/// The name of the database that writes go to, when it is not the one with this end.
pub async fn another_database(end: &str) -> laravel::Result<Option<String>> {
    // Only a transaction surely goes where the writes go.
    let name =
        db::transaction(async |_| db::query!("SELECT current_database()::text").scalar::<String>().await).await?;
    let name = name.unwrap_or_default();
    Ok((!name.ends_with(&format!("_{end}"))).then_some(name))
}

/// Drops all tables and makes them again, in the database with this end and in no other one.
pub async fn build(app: &Application, end: &str) {
    match another_database(end).await {
        Ok(None) => {}
        Ok(Some(name)) => panic!("this test would empty the database {name}"),
        // The first run on this machine: `migrate:fresh` makes it.
        Err(error) if format!("{error:?}").contains(&format!("_{end}\" does not exist")) => {}
        Err(error) => panic!("which database is this? {error:?}"),
    }
    app.command("migrate:fresh --force").await.assert_successful();
}
