use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
///
/// Point `.env.testing` at a `sokmo_test` database so tests run on its copies (`sokmo_test_1`, ...)
/// and never on the dev database.
pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    configure_without_transaction().refresh_database()
}

/// For a test about commits: its writes stay, so it brings its own database.
pub fn configure_without_transaction() -> ApplicationBuilder {
    crate::configure().for_testing(env!("CARGO_MANIFEST_DIR")).with_envs([
        ("APP_ENV", "testing"),
        ("APP_DEBUG", "true"),
        ("BCRYPT_ROUNDS", "4"),
        ("BROADCAST_CONNECTION", "discard"),
        ("CACHE_STORE", "memory"),
        ("FEATURE_STORE", "memory"),
        ("INERTIA_SSR", "false"),
        ("MAIL_MAILER", "log"),
        ("OTEL_SDK_DISABLED", "true"),
        ("QUEUE_CONNECTION", "sync"),
        ("SEARCH_ENGINE", "database"),
        ("SESSION_DRIVER", "memory"),
        ("SMS_SENDER", "log"),
        // Health checks retry every 10 ms and give up after 1 second instead of 30.
        ("SOKMO_HEALTH_TIMEOUT", "1"),
        ("SOKMO_HEALTH_INTERVAL_MS", "10"),
        // Most tests sign in as owners without two-factor sign-in; tests/accounts/two_factor_required.rs
        // turns the requirement on.
        ("SOKMO_REQUIRE_TWO_FACTOR", "false"),
        ("WORKFLOW_STORE", "memory"),
    ])
}
