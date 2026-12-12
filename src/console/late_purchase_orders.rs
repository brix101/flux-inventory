use laravel::console::{Console, command};

/// Notify the creators of late purchase orders now, as the hourly `late-purchase-orders` task does.
#[command("purchase-orders:notify-late")]
async fn notify_late(console: &mut Console) -> laravel::Result<()> {
    let notified = crate::late_purchase_orders::notify_late_purchase_orders().await?;
    console.success(format!("Notified {notified} late purchase order(s)."));
    Ok(())
}
