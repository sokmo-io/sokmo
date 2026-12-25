use laravel::db::Connection;

/// Can run again: a reason that is clean stays as it is.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    crate::actions::diary_reasons::clean_stored(db).await
}
