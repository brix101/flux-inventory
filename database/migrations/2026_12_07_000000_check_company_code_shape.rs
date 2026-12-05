use laravel::db::AnyTransaction;

/// A company code is the first segment of every company URL, so keep it a plain slug:
/// lowercase letters and digits in hyphen-separated words, never a dot or a slash.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "alter table companies add constraint companies_code_check \
         check (code ~ '^[a-z0-9]+(-[a-z0-9]+)*$')",
    )
    .statement()
    .await?;

    Ok(())
}
