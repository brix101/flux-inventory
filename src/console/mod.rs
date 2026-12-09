mod inspire;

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
}

/// Deletes notifications older than 90 days, read or not.
pub async fn prune_notifications() -> laravel::Result<()> {
    let deleted = notifications::prune().await?;
    tracing::info!(deleted, "Pruned old notifications");
    Ok(())
}
