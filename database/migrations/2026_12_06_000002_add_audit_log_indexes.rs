use laravel::db::AnyTransaction;

/// The audit log page filters by user, event and record type, newest first, in one company.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("audit_logs", |table| {
            table.index(["company_id", "user_id", "id"]);
            table.index(["company_id", "event", "id"]);
            table.index(["company_id", "record_type", "id"]);
        })
        .await
}
