use laravel::db::AnyTransaction;

/// An edit to a shared record with an owner (a product) shows in the owning company's Audit log
/// too: one entry, whose `company_id` stays the company the edit was made from. Like `company_id`,
/// no foreign key, so deleting a company never touches the log. Nullable without a default, so
/// adding it doesn't rewrite the table.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("audit_logs", |table| {
            table.big_integer("owner_company_id").nullable();
        })
        .await?;

    tx.query(
        "create index audit_logs_owner_company_id_id_index on audit_logs (owner_company_id, id) \
         where owner_company_id is not null",
    )
    .statement()
    .await?;

    Ok(())
}
