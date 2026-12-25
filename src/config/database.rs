use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};
use laravel::db::AssertSqlSafe;

/// No page and no job may keep a question open longer than this.
const STATEMENT_SECONDS: u32 = 30;

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::from_env(env);
    // The installer gives migrations longer, because an index of a large table takes minutes.
    let seconds = env.get("SOKMO_DB_STATEMENT_SECONDS").unwrap_or(STATEMENT_SECONDS);

    database
        .add_connection(
            "postgres",
            ConnectionConfig::new("postgres://127.0.0.1/sokmo")
                .initialize("SET lock_timeout = '5s'")
                .initialize(AssertSqlSafe(format!("SET statement_timeout = '{seconds}s'"))),
        )
        .apply_env(env);

    database
}
