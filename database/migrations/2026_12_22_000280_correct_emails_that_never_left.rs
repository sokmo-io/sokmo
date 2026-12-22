use laravel::db::{self, Transaction};

use crate::notifications::NO_MAIL_SERVER;
use crate::support::mail::mail_is_set_up;

/// A panel without a mail server wrote its emails to the log and called them sent.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if mail_is_set_up() {
        return Ok(());
    }
    db::query!(
        tx,
        "UPDATE notification_deliveries SET status = 'failed', error = {NO_MAIL_SERVER}, sent_at = NULL
         WHERE status = 'sent' AND channel_id IN (SELECT id FROM notification_channels WHERE kind = 'email')"
    )
    .update()
    .await?;
    Ok(())
}
