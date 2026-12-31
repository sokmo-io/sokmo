use laravel::db;
use laravel::testing::prelude::*;

#[laravel::test]
async fn deployment_history_and_active_runs_are_indexed(_app: Application) -> laravel::Result<()> {
    let db = db::default_connection()?;
    assert!(db.schema().has_index("deployments", ["site_id", "id"]).await?);
    assert!(db.schema().has_index("deployments", ["site_id", "created_at"]).await?);

    let predicate = db::query!(
        "SELECT pg_get_expr(indpred, indrelid) FROM pg_index
         WHERE indexrelid = 'deployments_active_index'::regclass AND indisvalid"
    )
    .scalar::<String>()
    .await?
    .or_abort(404)?;
    assert!(predicate.contains("queued") && predicate.contains("running"));
    assert!(db.schema().has_index("deployments", "deployments_open_index").await?);
    Ok(())
}

#[laravel::test]
async fn each_foreign_key_leads_a_full_index(_app: Application) -> laravel::Result<()> {
    let missing = db::query!(
        "SELECT conrelid::regclass::text || '.' || conname AS name
         FROM pg_constraint c
         WHERE contype = 'f' AND connamespace = current_schema()::regnamespace
           AND NOT EXISTS (
             SELECT 1 FROM pg_index i
             WHERE i.indrelid = c.conrelid AND i.indisvalid AND i.indpred IS NULL
               AND i.indkey[0] = c.conkey[1]
           )"
    )
    .scalar::<String>()
    .await?;
    assert_eq!(missing, None);
    Ok(())
}

/// A migration may add a check without reading the table. A later one has to do that.
#[laravel::test]
async fn each_check_was_made_for_the_rows_from_before(_app: Application) -> laravel::Result<()> {
    let unchecked = db::query!(
        "SELECT conrelid::regclass::text || '.' || conname FROM pg_constraint
         WHERE NOT convalidated AND connamespace = current_schema()::regnamespace"
    )
    .scalar::<String>()
    .await?;
    assert_eq!(unchecked, None);
    Ok(())
}

#[laravel::test]
async fn the_last_good_backup_is_found_by_its_beginning(_app: Application) -> laravel::Result<()> {
    let built = db::query!(
        "SELECT string_agg(indexrelid::regclass::text, ' ' ORDER BY indexrelid::regclass::text) FROM pg_index
         WHERE indisvalid AND indexrelid::regclass::text
           IN ('backups_good_per_site', 'backups_newest_good_per_site', 'deployments_untold')"
    )
    .scalar::<String>()
    .await?;
    assert_eq!(
        built.as_deref(),
        Some("backups_newest_good_per_site deployments_untold")
    );
    Ok(())
}

#[path = "../../database/migrations/2026_12_26_000581_index_pushes_that_wait.rs"]
mod index_pushes_that_wait;

#[laravel::test]
async fn the_index_of_pushes_is_built_beside_the_work_of_the_panel(_app: Application) -> laravel::Result<()> {
    let valid = db::query!("SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('sites_next_push')")
        .scalar::<bool>()
        .await?;
    assert_eq!(valid, Some(true));
    // The one that changes the tables holds them, so it may not read them for an index too.
    let holds = include_str!("../../database/migrations/2026_12_24_000548_let_sites_build_on_their_server.rs");
    assert!(!holds.contains(" ON sites "));
    // PostgreSQL refuses only the way that holds nobody up inside a transaction.
    let built = db::transaction(async |tx| {
        tx.query("DROP INDEX sites_next_push").statement().await?;
        index_pushes_that_wait::migrate(&db::default_connection()?).await
    })
    .await;
    let refused = built.expect_err("the build holds the table");
    assert!(
        format!("{refused:?}").contains("CREATE INDEX CONCURRENTLY cannot run inside a transaction block"),
        "{refused:?}"
    );
    Ok(())
}

fn for_an_upgrade() -> Application {
    app::testing::configure()
        .with_env("SOKMO_DB_STATEMENT_SECONDS", "2400")
        .create()
}

fn with_one_second() -> Application {
    app::testing::configure()
        .with_env("SOKMO_DB_STATEMENT_SECONDS", "1")
        .create()
}

/// Builds an index that takes 1.5 seconds, as a large table does.
async fn slow_index() -> laravel::Result<()> {
    for sql in [
        "CREATE FUNCTION slow_key(id int) RETURNS int IMMUTABLE LANGUAGE plpgsql AS
         $$ BEGIN PERFORM pg_sleep(0.5); RETURN id; END $$",
        "CREATE TABLE large_history AS SELECT generate_series(1, 3) AS id",
        "CREATE INDEX large_history_key ON large_history (slow_key(id))",
    ] {
        db::default_connection()?.query(sql).statement().await?;
    }
    Ok(())
}

async fn limit() -> laravel::Result<Option<String>> {
    db::query!("SELECT current_setting('statement_timeout') || ' ' || current_setting('lock_timeout')")
        .scalar::<String>()
        .await
}

#[laravel::test]
async fn a_page_may_ask_for_half_a_minute(_app: Application) -> laravel::Result<()> {
    assert_eq!(limit().await?.as_deref(), Some("30s 5s"));
    Ok(())
}

#[laravel::test(app = for_an_upgrade)]
async fn an_upgrade_has_time_for_a_large_index(_app: Application) -> laravel::Result<()> {
    assert_eq!(limit().await?.as_deref(), Some("40min 5s"));
    slow_index().await
}

#[laravel::test(app = with_one_second)]
async fn an_index_that_takes_longer_than_the_limit_is_stopped(_app: Application) -> laravel::Result<()> {
    let stopped = slow_index().await.expect_err("the limit must stop it");
    assert!(stopped.to_string().contains("statement timeout"), "{stopped}");
    Ok(())
}
