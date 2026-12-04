use laravel::db;

use crate::models::Company;

#[derive(db::FromRow)]
struct Issued {
    number: i64,
}

/// Hands out the company's next document number for `code`, such as `QT-2026-00001`.
///
/// One statement creates or bumps the sequence row and returns the number, so two saves at the
/// same moment can't get the same number, inside a transaction or not. Called inside the
/// transaction that saves the document, the row stays locked until that transaction ends, and a
/// save that rolls back gives its number back. Each company, code and year counts from 1; the
/// year is the company's local year. `code` is 1 to 8 uppercase letters.
pub async fn next(company: &Company, code: &str) -> laravel::Result<String> {
    if code.is_empty() || code.len() > 8 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(laravel::Error::msg(format!(
            "Document code {code:?} must be 1 to 8 uppercase letters."
        )));
    }
    let year = i32::from(laravel::now().in_tz(&company.timezone)?.year());
    let company_id = company.id;
    let now = laravel::now().timestamp();

    let issued = db::query!(
        "INSERT INTO document_sequences (company_id, code, year, next_number, created_at, updated_at) \
         VALUES ({company_id}, {code}, {year}, 2, {now}, {now}) \
         ON CONFLICT (company_id, code, year) DO UPDATE \
         SET next_number = document_sequences.next_number + 1, updated_at = excluded.updated_at \
         RETURNING next_number - 1 AS number"
    )
    .insert_returning_as::<Issued>()
    .await?
    .ok_or_else(|| laravel::Error::msg("The document sequence returned no number."))?;

    Ok(format!("{code}-{year}-{:05}", issued.number))
}
