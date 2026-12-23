//! Writes that survive a lost connection. Outside a transaction the framework sends a query once more
//! when the connection breaks, also when the database had already saved it: docs/decisions/0030.

use laravel::db::{self, Builder};
use laravel::model::Model;

/// Writes this once, never twice: what is in a transaction is not sent again. It joins the one that
/// is open.
pub(crate) async fn once<T>(write: impl IntoFuture<Output = laravel::Result<T>>) -> laravel::Result<T> {
    if db::in_transaction()? {
        return write.await;
    }
    db::transaction(async |_| write.await).await
}

/// Whether a conditional update was won. Sent again, it changes no row, but the row then holds the
/// ID that only this worker wrote. `mine` looks for it.
pub(crate) async fn won<M: Model>(changed: u64, mine: Builder<M>) -> laravel::Result<bool> {
    Ok(changed > 0 || mine.exists().await?)
}
