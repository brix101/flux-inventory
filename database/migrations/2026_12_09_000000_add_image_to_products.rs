use laravel::db::AnyTransaction;

/// A product's main image, as folders on the private disk (`products/{id}/{version}/`).
/// `image_version` is the one shown; `image_pending_version` is an upload the optimizer job is
/// still working on, shown once both sizes are written. Both are UUIDs.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("products", |table| {
            table.string("image_version").length(36).nullable();
            table.string("image_pending_version").length(36).nullable();
        })
        .await
}
