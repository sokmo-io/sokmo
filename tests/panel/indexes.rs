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
