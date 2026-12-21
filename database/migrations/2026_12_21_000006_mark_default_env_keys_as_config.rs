use laravel::db::Transaction;

/// The settings Sokmo writes into every new .env are not secrets. Existing sites list them as
/// Config so their owners can read them; a name already listed is not added twice.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(
        "UPDATE sites SET environment_config_keys = (
            SELECT jsonb_agg(DISTINCT name) FROM (
                SELECT jsonb_array_elements_text(environment_config_keys) AS name
                UNION
                SELECT unnest(ARRAY['APP_ENV','APP_DEBUG','APP_URL','LOG_CHANNEL','CACHE_STORE','QUEUE_CONNECTION','SESSION_DRIVER'])
            ) AS names
        )",
    )
    .statement()
    .await?;
    Ok(())
}
