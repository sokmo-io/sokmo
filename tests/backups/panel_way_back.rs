//! The way back from the recovery file and one copy, with the real `pg_dump` and `pg_restore`. They must fit
//! the server, so this runs by its name only: `scripts/test-postgresql-versions.sh` does it for each version.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::support;

use crate::support::backups::{World, confirmed, open};
use app::actions::panel_copies;
use app::models::{BackupStatus, PanelCopy, Server, StorageConnection};
use app::services::panel_dump::PanelDumper;
use app::services::public_http::Resolver;
use laravel::config::Env;
use laravel::config::app::App;
use laravel::config::database::Source;
use laravel::crypt::Encrypter;
use laravel::model::update;
use laravel::testing::prelude::*;
use url::Url;

/// The programs of one version, such as `/usr/lib/postgresql/18/bin`, or the ones that everybody finds.
fn program(name: &str) -> PathBuf {
    std::env::var_os("SOKMO_TEST_PG_BIN").map_or_else(|| name.into(), |folder| Path::new(&folder).join(name))
}

fn database_url(app: &Application) -> Url {
    let database = &app.config().database;
    let Source::Url(url) = &database.connections[&database.default].source else {
        panic!("the test database has no URL");
    };
    Url::parse(url).unwrap()
}

/// `pg_dump` sees only what is committed, so the test has a database of its own.
fn app_that_commits() -> Application {
    let mut url = database_url(&app::testing::configure().create());
    url.set_path(&format!("{}_whole", url.path()));
    // Somebody chose another cipher, and changed the key at some time.
    let before = format!("base64:{BEFORE}");
    app::testing::configure_without_transaction()
        .with_envs([
            ("DATABASE_URL", url.as_str()),
            ("SOKMO_STORAGE_ALLOW_PRIVATE_ENDPOINTS", "true"),
            ("APP_KEY", &format!("base64:{SINCE}")),
            ("APP_PREVIOUS_KEYS", &before),
            ("APP_CIPHER", "AES-256-GCM"),
        ])
        .create()
}

/// Keys of the test alone: 32 bytes each.
const BEFORE: &str = "QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI=";
const SINCE: &str = "U1NTU1NTU1NTU1NTU1NTU1NTU1NTU1NTU1NTU1NTU1M=";

/// Runs a program of PostgreSQL on a database of the test's own server, and returns what it says.
fn runs(name: &str, arguments: &[&str], url: &Url) -> String {
    let done = Command::new(program(name))
        .args(arguments)
        .arg("--dbname")
        .arg(url.as_str())
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
    String::from_utf8(done.stdout).unwrap().trim().to_owned()
}

#[laravel::test(app = app_that_commits)]
#[ignore = "needs the pg_dump of the server: scripts/test-postgresql-versions.sh"]
async fn a_file_and_a_copy_bring_every_secret_back(app: Application) -> laravel::Result<()> {
    let url = database_url(&app);
    app.command("migrate:fresh --force").await.assert_successful();
    let world = World::ready(app).await?;
    let mut server = Server::find_or_fail(world.site.server_id).await?;
    update!(server {
        ssh_private_key: "the way to the server"
    })
    .await?;
    let mut site = world.site.clone();
    support::seed_secrets(&mut site).await?;
    // Saved before the key changed, and never since.
    let old = App {
        key: Some(format!("base64:{BEFORE}")),
        previous_keys: Vec::new(),
        ..world.app.config().app.clone()
    };
    let of_before = Encrypter::from_config(&old)
        .unwrap()
        .encrypt_string("locked with the key of before")
        .unwrap();
    laravel::db::query!("UPDATE sites SET environment_before = {of_before}")
        .update()
        .await?;
    laravel::db::query!("INSERT INTO sessions (id, payload, last_activity) VALUES ('of-before', 'x', now())")
        .statement()
        .await?;

    let turned_on = world
        .app
        .put("/backups/panel")
        .acting_as(&world.owner)
        .json(json!({}))
        .await;
    turned_on.assert_redirect();
    let copy = PanelCopy::query().first_or_fail().await?;
    let dumper = match std::env::var_os("SOKMO_TEST_PG_BIN") {
        Some(_) => PanelDumper::with_program(program("pg_dump")),
        None => (*world.app.resolve::<PanelDumper>().await).clone(),
    };
    panel_copies::run(&dumper, &Resolver::default(), copy.id).await?;
    let copy = PanelCopy::find_or_fail(copy.id).await?;
    assert_eq!(copy.status, BackupStatus::Succeeded, "{:?}", copy.error);
    // The file is taken after the copy, as an owner does it who turned the copies on just now.
    let answer = world
        .app
        .post("/backups/recovery-file")
        .acting_as(&world.owner)
        .with_session(confirmed())
        .json(json!({}))
        .await;
    let file = answer.json()["content"].as_str().unwrap().to_owned();
    let sealed = world.s3.contents().objects.values().next().unwrap().clone();

    // From here on there is only the file and the copy.
    let folder = tempfile::tempdir()?;
    let dump = folder.path().join("opened.dump");
    fs::write(&dump, open(&file, &sealed))?;
    let mut back = url.clone();
    back.set_path(&format!("{}_back", url.path()));
    let name = back.path().trim_start_matches('/').to_owned();
    runs("psql", &["-qXc", &format!("DROP DATABASE IF EXISTS \"{name}\"")], &url);
    runs("psql", &["-qXc", &format!("CREATE DATABASE \"{name}\"")], &url);
    runs("pg_restore", &["--exit-on-error", dump.to_str().unwrap()], &back);

    // A new server has the settings of the installer, and these lines of the file. This panel's own do not count.
    let lines = file.lines().map(|line| line.trim_start_matches(['#', ' ']));
    let lines = lines.filter(|line| line.starts_with("APP_"));
    let fresh = App::from_env(&Env::from_iter(lines.filter_map(|line| line.split_once('='))));
    let opener = Encrypter::from_config(&fresh).unwrap();
    // Every text of every table that this panel encrypted, whatever its name is.
    let columns = runs(
        "psql",
        &[
            "-XAtc",
            "SELECT format('SELECT %L, %I::text FROM %I WHERE %I::text LIKE ''eyJpdiI6%%'';', table_name || '.' || column_name, column_name, table_name, column_name)
             FROM information_schema.columns WHERE table_schema = 'public' AND data_type IN ('text', 'character varying')",
        ],
        &back,
    );
    let mut opened = Vec::new();
    for line in runs("psql", &["-XAtqc", &columns], &back).lines() {
        let (column, secret) = line.split_once('|').unwrap();
        let text = opener
            .decrypt_string(secret)
            .unwrap_or_else(|_| panic!("{column} stays closed"));
        opened.push((column.to_owned(), text));
    }
    for (column, part) in [
        ("servers.ssh_private_key", "the way to the server"),
        ("storage_connections.keys", support::s3::SECRET_KEY),
        ("panel_copy_plans.private_key", "AGE-SECRET-KEY-"),
        ("backup_keys.private_key", "AGE-SECRET-KEY-"),
        ("sites.environment", "="),
        ("sites.environment_before", "locked with the key of before"),
    ] {
        assert!(
            opened.iter().any(|(name, text)| name == column && text.contains(part)),
            "{column}"
        );
    }
    // The copy says nothing of its own file. A panel that starts from it would take that for the rest of a copy
    // that broke off, and remove it from storage.
    let itself = "SELECT status, object_key IS NULL FROM panel_copies";
    assert_eq!(runs("psql", &["-XAtc", itself], &back), "running|t");
    // What waited then does not run again.
    let count = |table: &str| runs("psql", &["-XAtc", &format!("SELECT count(*) FROM {table}")], &back);
    assert_eq!(count("sessions"), "0");
    assert_eq!(count("servers"), Server::query().count().await?.to_string());
    assert_eq!(
        count("storage_connections"),
        StorageConnection::query().count().await?.to_string()
    );
    assert_eq!(
        count("migrations"),
        runs("psql", &["-XAtc", "SELECT count(*) FROM migrations"], &url)
    );
    Ok(())
}
