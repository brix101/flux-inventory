mod inspire;
mod late_purchase_orders;

use laravel::schedule::{self, Schedule};

use crate::notifications;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.command("inspire").hourly();
    schedule
        .call(prune_notifications)
        .name("prune-notifications")
        .daily()
        .on_one_runner();
    // Hourly, because each company waits for 07:00 in its own timezone and the scheduler runs in UTC.
    schedule
        .call(notify_late_purchase_orders)
        .name("late-purchase-orders")
        .hourly()
        .on_one_runner()
        .without_overlapping();
}

/// Deletes notifications older than 90 days, read or not.
pub async fn prune_notifications() -> laravel::Result<()> {
    let deleted = notifications::prune().await?;
    tracing::info!(deleted, "Pruned old notifications");
    Ok(())
}

/// Tells the creators of late purchase orders, once per expected date (`late_purchase_orders`).
pub async fn notify_late_purchase_orders() -> laravel::Result<()> {
    let notified = crate::late_purchase_orders::notify_late_purchase_orders().await?;
    tracing::info!(notified, "Notified late purchase orders");
    Ok(())
}
