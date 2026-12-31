use std::net::IpAddr;
use std::sync::Arc;

use async_trait::async_trait;
use laravel::Application;
use laravel::foundation::ApplicationBuilder;

use crate::services::dns::Resolver;
use crate::services::own_settings::SettingsFile;

/// The DNS of a test that brings none of its own. It gives no answer, so no name leaves the machine.
struct NoDns;

#[async_trait]
impl Resolver for NoDns {
    async fn addresses(&self, _domain: &str) -> laravel::Result<Vec<IpAddr>> {
        Err(laravel::Error::msg("a test asks no real DNS"))
    }
}

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
///
/// Point `.env.testing` at a `sokmo_test` database so tests run on its copies (`sokmo_test_1`, ...)
/// and never on the dev database.
pub fn create() -> Application {
    configure().create()
}

#[cfg(test)]
pub(crate) fn in_memory() -> Application {
    configure_without_transaction().create()
}

#[cfg(test)]
pub(crate) fn agent(runner: &sokmo_engine::FakeRunner) -> crate::services::remote::Connection {
    use crate::services::remote::Connection;
    use sokmo_engine::ServerTarget;

    let target = ServerTarget {
        host: "203.0.113.10".into(),
        port: 22,
        user: "sokmo".into(),
        key_path: "/keys/server".into(),
        web_server: Default::default(),
    };
    Connection::new(target, Arc::new(runner.clone()))
}

/// Poll a live worker past its first claim, moving the cache clock with the renewal timer.
#[cfg(test)]
pub(crate) async fn keep_working(app: &Application, mut worker: impl Future + Unpin) {
    use laravel::time::ToSpan;
    use std::time::Duration;

    for _ in 0..6 {
        tokio::select! {
            biased;
            _ = &mut worker => panic!("the worker stopped early"),
            () = tokio::time::sleep(Duration::from_secs(21)) => {}
        }
        app.travel(21.seconds());
    }
}

pub fn configure() -> ApplicationBuilder {
    configure_without_transaction().refresh_database()
}

/// For a test about commits: its writes stay, so it brings its own database.
pub fn configure_without_transaction() -> ApplicationBuilder {
    let app = crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_services(|app| {
            app.instance_as(Arc::new(NoDns) as Arc<dyn Resolver>);
            // The `.env` of whoever runs the tests has settings of their own.
            app.instance(SettingsFile::at("/nonexistent/.env"));
        });
    app.with_envs([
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
