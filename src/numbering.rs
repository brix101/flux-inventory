use laravel::db::{self, col, values};

use crate::models::Company;

/// Hands out the company's next document number for `code`, such as `QT-2026-00001`.
///
/// Call it inside the transaction that saves the document: the sequence row stays locked
/// until that transaction ends, so two saves at the same moment can't get the same number,
/// and a save that rolls back gives its number back. Each company, code and year counts
/// from 1; the year is the company's local year.
pub async fn next(company: &Company, code: &str) -> laravel::Result<String> {
    let year = i32::from(laravel::now().in_tz(&company.timezone)?.year());
    let row = col("company_id").eq(company.id) & col("code").eq(code) & col("year").eq(year);
    let now = laravel::now().timestamp();

    db::table("document_sequences")
        .insert_or_ignore([values! {
            company_id: company.id,
            code: code,
            year: year,
            next_number: 1_i64,
            created_at: now,
            updated_at: now,
        }])
        .await?;

    let number: i64 = db::table("document_sequences")
        .filter(row.clone())
        .lock_for_update()
        .value("next_number")
        .await?
        .ok_or_else(|| laravel::abort(500))?;

    db::table("document_sequences")
        .filter(row)
        .increment("next_number", 1)
        .await?;

    Ok(format!("{code}-{year}-{number:05}"))
}
