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
