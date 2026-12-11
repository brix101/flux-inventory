use laravel::db::AnyTransaction;

/// Approving purchase orders comes from a group, with its limit (Sprint 14), so an override can
/// no longer grant `purchase-orders:approve`. Older grants gave no limit and the engine already
/// ignores them; remove them so every screen agrees. Denials stay. No history: it's the app's
/// own change, like the new default permissions in the purchasing tables migration.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "delete from permission_overrides \
         where permission = 'purchase-orders:approve' and granted",
    )
    .statement()
    .await?;

    Ok(())
}
