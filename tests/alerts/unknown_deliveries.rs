use laravel::testing::prelude::*;

#[test]
fn a_new_delivery_status_is_unknown() {
    let name: app::notifications::DeliveryStatus = serde_json::from_value(json!("handed_over")).unwrap();
    assert_eq!(json!(name), "unknown");
}

#[laravel::test]
async fn a_new_status_is_shown_and_only_the_held_message_goes_out(app: Application) -> laravel::Result<()> {
    use crate::unknown_channels::{channel, waiting};
    use app::notifications::{DeliverNotification, Delivery, DeliveryStatus, release_held};
    use laravel::{db, queue};

    let (user, team) = crate::support::owner().await?;
    let channel = channel(&team, "On call").await?;
    let other = waiting(&channel, DeliveryStatus::Held).await?;
    let odd = waiting(&channel, DeliveryStatus::Sent).await?;
    let id = odd.id.cast_signed();
    db::query!("UPDATE notification_deliveries SET status = 'handed_over' WHERE id = {id}")
        .update()
        .await?;
    app.get("/notifications")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("channels.0.last_delivery.status", "unknown")
        .equals("deliveries.0.status", "unknown")
        .equals("deliveries.1.status", "held");
    let queue = queue::fake();
    release_held().await?;
    queue.assert_pushed_times::<DeliverNotification>(1);
    queue.assert_pushed_where::<DeliverNotification>(|job| job.delivery.id == other.id);
    app.job(DeliverNotification {
        delivery: Delivery::find_or_fail(odd.id).await?,
    })
    .await
    .assert_succeeded();
    app.assert_database_has(
        "notification_deliveries",
        json!({"id": id, "status": "handed_over", "attempts": 0}),
    )
    .await;
    Ok(())
}
