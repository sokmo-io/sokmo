use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::from_env(env);

    database
        .add_connection(
            "postgres",
            ConnectionConfig::new("postgres://127.0.0.1/sokmo")
                .initialize("SET lock_timeout = '5s'")
                .initialize("SET statement_timeout = '30s'"),
        )
        .apply_env(env);

    database
}
