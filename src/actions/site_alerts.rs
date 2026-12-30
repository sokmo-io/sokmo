//! The alert about a site whose environment update or removal failed. It is saved with that end, as it
//! will be sent, and goes when its deliveries are saved. A new try or the end of the site leaves it.

use laravel::db::{self, Json};
use laravel::model::create;

use crate::models::OwedNotice;
use crate::notifications::{Notice, notify};

/// For the transaction that saves the end. [`tell`] comes after it.
pub(crate) async fn owe(notice: Notice) -> laravel::Result<()> {
    create!(OwedNotice {
        team_id: notice.team_id,
        notice: Json(notice.into()),
    })
    .await?;
    Ok(())
}

/// Sends what is still owed, each by itself. Trouble with one is for the next minute's check.
pub(crate) async fn tell() {
    let owed = OwedNotice::query().order_by(OwedNotice::id).pluck(OwedNotice::id).await;
    let owed = owed.unwrap_or_else(|error| {
        tracing::error!(%error, "could not read which alerts are still to send");
        Vec::new()
    });
    for id in owed {
        if let Err(error) = Box::pin(tell_one(id)).await {
            tracing::error!(id, %error, "could not tell that a change of a site failed");
        }
    }
}

async fn tell_one(id: u64) -> laravel::Result<()> {
    db::transaction(async |_| {
        let Some(owed) = OwedNotice::query().lock_for_update().find(id).await? else {
            return Ok(());
        };
        Box::pin(notify(owed.notice.0.clone())).await?;
        owed.delete().await
    })
    .await
}
