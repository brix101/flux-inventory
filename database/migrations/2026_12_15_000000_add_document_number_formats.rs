use laravel::db::AnyTransaction;
use laravel::db::sqlx::AssertSqlSafe;

/// Editable document numbers (Sprint 13): each company may set a document type's prefix pattern
/// and digits (`document_number_formats`, a row only once edited; none means the type's default
/// `{CODE}{yy}` with 5 digits, `numbering::DOCUMENT_TYPES`), and the counters count per company
/// and filled-in prefix (stored lowercase) instead of per code and year.
///
/// No document uses a number yet: each old counter row becomes its code's default prefix for
/// that year (`PO`, 2026 → `po26`), keeping its next number.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("document_number_formats", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.string("code").length(8);
            table.string("prefix").length(20);
            table.small_integer("padding");
            table.timestamps();

            table.unique(["company_id", "code"]);
        })
        .await?;

    // The same pattern rules as `companies_sku_prefix_check` and `numbering::check_prefix_pattern`.
    for statement in [
        "alter table document_number_formats add constraint document_number_formats_code_check \
         check (code ~ '^[A-Z]{1,8}$')",
        "alter table document_number_formats add constraint document_number_formats_prefix_check \
         check (prefix ~ '^([A-Z0-9/._-]|\\{year\\}|\\{yy\\}|\\{month\\})*([A-Z/._-]|\\{year\\}|\\{yy\\}|\\{month\\})$' \
                and (strpos(prefix, '{month}') = 0 \
                     or strpos(prefix, '{year}') > 0 or strpos(prefix, '{yy}') > 0))",
        "alter table document_number_formats add constraint document_number_formats_padding_check \
         check (padding between 1 and 10)",
    ] {
        tx.query(statement).statement().await?;
    }

    tx.schema()
        .alter("document_sequences", |table| {
            table.string("prefix").length(32).nullable();
        })
        .await?;

    let convert = format!(
        "update document_sequences set prefix = {}",
        crate::numbering::LEGACY_COUNTER_PREFIX_SQL
    );
    tx.query(AssertSqlSafe(convert)).statement().await?;

    for statement in [
        // Dropping the columns drops the old (company_id, code, year) unique index with them.
        "alter table document_sequences drop column code, drop column year",
        "alter table document_sequences alter column prefix set not null",
        "alter table document_sequences add constraint document_sequences_company_id_prefix_unique \
         unique (company_id, prefix)",
        "alter table document_sequences add constraint document_sequences_prefix_check \
         check (prefix = lower(prefix))",
        "alter table document_sequences add constraint document_sequences_next_number_check \
         check (next_number >= 1)",
    ] {
        tx.query(statement).statement().await?;
    }

    Ok(())
}
