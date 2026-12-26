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

/// A transaction with its work and its result on the heap. `db::transaction` hands both through several calls, and a
/// debug build keeps room for them in each. With a whole site in it, that is a sixth of the stack of a worker.
pub(crate) async fn boxed_transaction<T>(work: impl AsyncFnOnce() -> laravel::Result<T>) -> laravel::Result<T> {
    let done = db::transaction(async |_| Box::pin(work()).await.map(Box::new)).await?;
    Ok(*done)
}

/// Whether a conditional update was won. Sent again, it changes no row, but the row then holds the
/// ID that only this worker wrote. `mine` looks for it.
pub(crate) async fn won<M: Model>(changed: u64, mine: Builder<M>) -> laravel::Result<bool> {
    Ok(changed > 0 || mine.exists().await?)
}
