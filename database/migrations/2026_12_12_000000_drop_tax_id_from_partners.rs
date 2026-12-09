use laravel::db::AnyTransaction;

/// Contacts no longer keep a tax ID (decided 2026-12-09), and gain a shared description: one note
/// about the contact that every company sees (each company's own notes stay on
/// `company_partners`). Postgres would drop the tax ID's unique index and shape check with the
/// column; they're dropped by name first so the intent is plain.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    for statement in [
        "drop index if exists partners_tax_id_unique",
        "alter table partners drop constraint if exists partners_tax_id_check",
    ] {
        tx.query(statement).statement().await?;
    }

    tx.schema()
        .alter("partners", |table| {
            table.drop_column("tax_id");
            table.text("description").nullable();
        })
        .await
}
