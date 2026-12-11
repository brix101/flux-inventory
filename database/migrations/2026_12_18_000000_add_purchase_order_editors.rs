use laravel::db::AnyTransaction;

/// Everyone who changed a PO's supplier or lines since its last approval counts as "own" for
/// approving it (decided 2026-12-11), not only the last of them. The set is a `jsonb` array of user
/// ids on the PO row: approvals read it with the row they already lock, and "Waiting for me" filters
/// on it with `json_contains`. Approving empties it. There is no foreign key: an id of a removed
/// account matches nobody.
///
/// Drafts and POs waiting for approval keep their last line editor; a PO approved since has an
/// empty set, as if approving had cleared it.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("purchase_orders", |table| {
            table.jsonb("editor_ids").default("[]");
        })
        .await?;

    tx.query(
        "update purchase_orders set editor_ids = jsonb_build_array(lines_changed_by) \
         where lines_changed_by is not null and state in ('draft', 'to_approve')",
    )
    .statement()
    .await?;

    tx.schema()
        .alter("purchase_orders", |table| {
            table.drop_column("lines_changed_by");
        })
        .await?;

    Ok(())
}
