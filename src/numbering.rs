use std::collections::HashSet;

use laravel::db;
use laravel::model::{create, update};
use laravel::time::civil;
use laravel::validation::{InvalidInput, invalid};
use serde::Serialize;

use crate::audit::{self, Audited, Record};
use crate::export;
use crate::models::{Company, CompanyName, DocumentNumberFormat};

#[derive(db::FromRow)]
struct Issued {
    number: i64,
}

// ---------------------------------------------------------------------------------------------
// Prefix patterns, shared by SKUs and document numbers (Sprint 13)
// ---------------------------------------------------------------------------------------------

/// The longest prefix pattern, placeholders included (`companies.sku_prefix` is varchar(20)).
pub const PREFIX_PATTERN_MAX_CHARS: usize = 20;

/// The digits a number may be padded to (`companies.sku_padding`, checked in the database).
pub const PADDING_DIGITS: std::ops::RangeInclusive<i16> = 1..=10;

/// The highest next number Settings → Company accepts.
pub const NEXT_NUMBER_MAX: i64 = 999_999_999;

/// The placeholders a prefix pattern may hold, filled in with the company's local date.
pub const PREFIX_PLACEHOLDERS: [&str; 3] = ["{year}", "{yy}", "{month}"];

const PREFIX_SEPARATORS: [char; 4] = ['-', '/', '.', '_'];

/// Why a prefix pattern (a SKU prefix, a document number prefix) is refused, as its field's
/// error, or `None` when it's fine. The same rules as the `companies_sku_prefix_check` database
/// check: capitals, digits, `- / . _` and `{year}`, `{yy}`, `{month}`, up to 20 characters, ending
/// with a letter, one of `- / . _` or a placeholder, never a typed digit (`ALP1` would read as
/// `ALP` and a number). A prefix ending in a placeholder's digits (`P{yy}` gives `P26`) can
/// in theory spell another prefix plus a number; the unique SKU index stays the last guard.
/// `{month}` needs `{year}` or `{yy}` too (otherwise each January would continue the last one).
/// Empty is refused too.
pub fn check_prefix_pattern(pattern: &str) -> Option<&'static str> {
    if pattern.is_empty() {
        return Some("Enter a prefix.");
    }
    if pattern.chars().count() > PREFIX_PATTERN_MAX_CHARS {
        return Some("Use at most 20 characters.");
    }
    let mut rest = pattern;
    let mut ends_with_digit = false;
    while let Some(c) = rest.chars().next() {
        if let Some(placeholder) = PREFIX_PLACEHOLDERS.iter().find(|p| rest.starts_with(**p)) {
            rest = &rest[placeholder.len()..];
            ends_with_digit = false;
        } else if c.is_ascii_uppercase() || c.is_ascii_digit() || PREFIX_SEPARATORS.contains(&c) {
            rest = &rest[c.len_utf8()..];
            ends_with_digit = c.is_ascii_digit();
        } else {
            return Some("Use capital letters, digits, - / . _ and {year}, {yy}, {month}.");
        }
    }
    if ends_with_digit {
        return Some("End the prefix with a capital letter, one of - / . _ or {year}, {yy}, {month}, not a digit.");
    }
    if pattern.contains("{month}") && !pattern.contains("{year}") && !pattern.contains("{yy}") {
        return Some("Use {month} together with {year} or {yy}.");
    }
    None
}

/// Fills in a prefix pattern's placeholders for `date`: `ALPHA-{year}-` on 3 March 2026 gives
/// `ALPHA-2026-`, `{yy}` gives `26` and `{month}` gives `03`.
pub fn fill_prefix(pattern: &str, date: civil::Date) -> String {
    pattern
        .replace("{year}", &format!("{:04}", date.year()))
        .replace("{yy}", &format!("{:02}", date.year().rem_euclid(100)))
        .replace("{month}", &format!("{:02}", date.month()))
}

/// A filled-in prefix, then the number padded to `padding` digits (more digits once it outgrows
/// them): `format_number("ALPHA-2026-", 42, 5)` is `ALPHA-2026-00042`.
pub fn format_number(prefix: &str, number: i64, padding: i16) -> String {
    let width = usize::try_from(padding).unwrap_or(0);
    format!("{prefix}{number:0width$}")
}

/// Today in the company's timezone (UTC when the zone is invalid, like `export::timezone`): the
/// date prefix patterns are filled in with.
pub fn company_today(company: &Company) -> civil::Date {
    laravel::now().with_time_zone(export::timezone(company)).date()
}

// ---------------------------------------------------------------------------------------------
// Automatic SKUs (Sprint 13)
// ---------------------------------------------------------------------------------------------

/// The digits a new company's SKUs are padded to (`companies.sku_padding`'s database default).
pub const DEFAULT_SKU_PADDING: i16 = 5;

/// The SKU prefix every company starts with (the `companies.sku_prefix` column default, so the
/// migration gave it to existing companies and every creation gets it): all companies share the
/// P series (`P2600001`, then `P2700001` in January) through the shared counter until an
/// administrator changes a prefix.
pub const DEFAULT_SKU_PREFIX: &str = "P{yy}";

/// The company's SKU prefix filled in for today in its timezone (UTC when the zone is invalid).
/// The counter counts per filled-in prefix, so the count starts again whenever this changes
/// (each year with `{year}`).
pub fn sku_prefix_today(company: &Company) -> String {
    fill_prefix(&company.sku_prefix, company_today(company))
}

/// Hands out the company's next automatic SKU, such as `P2600001`.
///
/// Call it inside the product's `audit::transaction`: one statement takes the higher of the
/// counter for today's filled-in prefix and one past the highest existing SKU of the series (see
/// [`highest_sku`]: archived products included, ignoring case), and moves the counter past it.
/// The row stays locked until the save ends, so two saves never get the same SKU, and a save that
/// rolls back gives its number back. Hand-edited or imported SKUs of the series are jumped.
/// Companies whose patterns fill in the same prefix share its counter.
///
/// Slice 3: `store` never reads a SKU from the client, and takes `company` from the route (the
/// current company), never from input. A SKU edited at the same moment can still take the
/// generated one first: wrap the whole save in [`explain_taken_sku`].
pub async fn next_sku(company: &Company) -> laravel::Result<String> {
    let prefix = sku_prefix_today(company);
    let key = prefix.to_lowercase();
    let length = prefix_length(&key)?;
    let padding = i32::from(company.sku_padding);
    let now = laravel::now().timestamp();

    let issued = db::query!(
        "WITH series AS ( \
             SELECT greatest({padding}::int, char_length(coalesce( \
                 (SELECT next_number FROM sku_sequences WHERE prefix = {key}), 1)::text)) AS digits \
         ), \
         taken AS ( \
             SELECT coalesce(max(substr(lower(p.sku), {length}::int + 1)::bigint), 0) + 1 AS lowest \
             FROM products p, series \
             WHERE left(lower(p.sku), {length}::int) = {key} \
               AND substr(lower(p.sku), {length}::int + 1) ~ '^[0-9]+$' \
               AND char_length(p.sku) - {length}::int <= series.digits \
               AND char_length(ltrim(substr(p.sku, {length}::int + 1), '0')) <= 9 \
         ) \
         INSERT INTO sku_sequences (prefix, next_number, created_at, updated_at) \
         SELECT {key}, taken.lowest + 1, {now}, {now} FROM taken \
         ON CONFLICT (prefix) DO UPDATE \
         SET next_number = greatest(sku_sequences.next_number, excluded.next_number - 1) + 1, \
             updated_at = excluded.updated_at \
         RETURNING next_number - 1 AS number"
    )
    .insert_returning_as::<Issued>()
    .await?
    .ok_or_else(|| laravel::Error::msg("The SKU sequence returned no number."))?;

    Ok(format_number(&prefix, issued.number, company.sku_padding))
}

/// The SKU [`next_sku`] would hand out now, without taking it: for the "Next: P2600042"
/// preview. Another save may take it first.
pub async fn peek_sku(company: &Company) -> laravel::Result<String> {
    let number = peek_sku_number(company).await?;
    Ok(format_number(&sku_prefix_today(company), number, company.sku_padding))
}

/// The number [`next_sku`] would hand out now for today's filled-in prefix (Settings → Company's
/// Next number field), without taking it.
pub async fn peek_sku_number(company: &Company) -> laravel::Result<i64> {
    let key = sku_prefix_today(company).to_lowercase();
    let counter = db::query!("SELECT next_number FROM sku_sequences WHERE prefix = {key}")
        .scalar::<i64>()
        .await?
        .unwrap_or(1);
    let lowest = highest_sku(company).await?.map_or(1, |highest| highest.number + 1);
    Ok(counter.max(lowest))
}

/// The existing product SKU of a series with the highest number, as stored, such as `P2600120`.
#[derive(Debug, Clone, PartialEq, Eq, db::FromRow)]
pub struct HighestSku {
    pub sku: String,
    pub number: i64,
}

/// The highest existing SKU of the company's series today (archived products included, ignoring
/// case): exactly the filled-in prefix followed by ASCII digits only, at most as many digits as
/// the series uses (its padding, or the counter's digits once it outgrew them) and at most
/// 999,999,999 as a number. Longer digit runs are other series or pasted codes (`P260600001` from
/// a `P{yy}{month}` pattern, a barcode `P264800012345678`) and never move the count; if one equals
/// a generated SKU, the unique index catches it ([`explain_taken_sku`]).
///
/// Slices 2 and 3: run `check_prefix_pattern` and the padding check before building an edited
/// `Company` for this or the other SKU helpers.
pub async fn highest_sku(company: &Company) -> laravel::Result<Option<HighestSku>> {
    let key = sku_prefix_today(company).to_lowercase();
    let length = prefix_length(&key)?;
    let padding = i32::from(company.sku_padding);
    db::query!(
        "WITH series AS ( \
             SELECT greatest({padding}::int, char_length(coalesce( \
                 (SELECT next_number FROM sku_sequences WHERE prefix = {key}), 1)::text)) AS digits \
         ) \
         SELECT p.sku, substr(lower(p.sku), {length}::int + 1)::bigint AS number \
         FROM products p, series \
         WHERE left(lower(p.sku), {length}::int) = {key} \
           AND substr(lower(p.sku), {length}::int + 1) ~ '^[0-9]+$' \
           AND char_length(p.sku) - {length}::int <= series.digits \
           AND char_length(ltrim(substr(p.sku, {length}::int + 1), '0')) <= 9 \
         ORDER BY number DESC, p.id \
         LIMIT 1"
    )
    .select_one_as::<HighestSku>()
    .await
}

/// Sets the number the next automatic SKU gets for the company's prefix filled in for today
/// (Settings → Company's Next number). Call it inside that save's `audit::transaction`, after
/// the company's new pattern is in `company` (saved or not; checked first, see [`highest_sku`]).
///
/// Refused on the `next_sku_number` field unless 1 to 999,999,999 and above the highest
/// existing SKU of the series ("P2600120 already exists. Pick 121 or more."), checked again
/// once the counter row is locked. It may go below the counter, never below an existing SKU. The
/// same number as now changes nothing.
///
/// History: "Next SKU number: 121 → 500" (event `updated`) on the company, merging into the
/// settings save's one entry, and the same line on every other company sharing the prefix today
/// (their next SKU moves too), each in its own Audit log.
pub async fn set_next_sku_number(company: &Company, number: i64) -> laravel::Result<()> {
    if !(1..=NEXT_NUMBER_MAX).contains(&number) {
        invalid!(next_sku_number => "Pick a number from 1 to 999,999,999.");
    }
    let key = sku_prefix_today(company).to_lowercase();

    audit::transaction(async || {
        let now = laravel::now().timestamp();
        db::query!(
            "INSERT INTO sku_sequences (prefix, next_number, created_at, updated_at) \
             VALUES ({key}, 1, {now}, {now}) ON CONFLICT (prefix) DO NOTHING"
        )
        .statement()
        .await?;
        db::query!("SELECT next_number FROM sku_sequences WHERE prefix = {key} FOR UPDATE")
            .scalar::<i64>()
            .await?;
        if let Some(highest) = highest_sku(company).await?
            && number <= highest.number
        {
            if highest.number >= NEXT_NUMBER_MAX {
                invalid!(next_sku_number => format!(
                    "{} is past the maximum; use another prefix.",
                    highest.sku
                ));
            }
            invalid!(next_sku_number => format!(
                "{} already exists. Pick {} or more.",
                highest.sku,
                highest.number + 1
            ));
        }
        let old = peek_sku_number(company).await?;
        if old == number {
            return Ok(());
        }
        // Each sharing company's line reads from its own view (its digits count other SKUs). A
        // company switching onto this prefix while the save runs may miss its line: accepted,
        // the counter itself is locked and stays right.
        let others = sharing(company).await?;
        let mut others_old = Vec::with_capacity(others.len());
        for other in &others {
            others_old.push(peek_sku_number(other).await?);
        }
        db::query!("UPDATE sku_sequences SET next_number = {number}, updated_at = {now} WHERE prefix = {key}")
            .update()
            .await?;
        audit::change(
            company.audit_record().await?,
            "updated",
            "Next SKU number",
            Some(old.to_string()),
            Some(number.to_string()),
        )
        .await?;
        for (other, old) in others.iter().zip(others_old) {
            let new = peek_sku_number(other).await?;
            if new == old {
                continue;
            }
            let record = Record::new("company", other.id, &other.name, Some(other.id));
            audit::change(
                record,
                "updated",
                "Next SKU number",
                Some(old.to_string()),
                Some(new.to_string()),
            )
            .await?;
        }
        Ok(())
    })
    .await
}

/// The other active companies whose pattern fills in (each in its own timezone) the same prefix as
/// `company`'s today, by name: they share its counter, which Settings → Company warns about. Pass
/// `company` with the pattern to compare (saved, or edited after `check_prefix_pattern`).
pub async fn companies_sharing_sku_prefix(company: &Company) -> laravel::Result<Vec<CompanyName>> {
    Ok(sharing(company).await?.into_iter().map(CompanyName::from).collect())
}

async fn sharing(company: &Company) -> laravel::Result<Vec<Company>> {
    let key = sku_prefix_today(company).to_lowercase();
    let others = Company::query()
        .filter(Company::id.ne(company.id) & Company::is_active.eq(true))
        .order_by(Company::name)
        .get()
        .await?;
    Ok(others
        .into_iter()
        .filter(|other| sku_prefix_today(other).to_lowercase() == key)
        .collect())
}

/// Wraps a product save that took a SKU from [`next_sku`] (the whole `audit::transaction`, so
/// the failed transaction has ended): when a SKU saved at the same moment took `sku` first, the
/// unique index's error becomes the `sku` field's "P2600004 was just taken by another product.
/// Save again." (saving again takes a later number). Any other result passes through.
pub async fn explain_taken_sku<T>(result: laravel::Result<T>, sku: &str) -> laravel::Result<T> {
    match result {
        Err(error) if db::is_unique_violation(&error) => {
            let key = sku.to_lowercase();
            let taken = db::query!("SELECT 1 FROM products WHERE lower(sku) = {key}")
                .scalar::<i32>()
                .await?
                .is_some();
            if taken {
                invalid!(sku => format!("{sku} was just taken by another product. Save again."));
            }
            Err(error)
        }
        other => other,
    }
}

/// Wraps a document save that took `number` from [`next`] (the whole `audit::transaction`, so the
/// failed transaction has ended): when the number was already in the document table, which two
/// patterns printing the same text can cause, the `(company_id, number)` unique index's error
/// becomes the `number` field's "PO2600004 was just taken by another purchase order. Save
/// again." (saving again takes a later number). `noun` names the document ("purchase order").
///
/// Every document table names that index `{table}_company_id_number_unique` (the schema
/// builder's name for `table.unique(["company_id", "number"])`); a unique violation on any other
/// index, such as the open-approval one, passes through unchanged. Keep document table names at
/// most 38 characters: Postgres cuts identifiers at 63, which would cut that suffix off.
pub async fn explain_taken_document_number<T>(
    result: laravel::Result<T>,
    number: &str,
    noun: &str,
) -> laravel::Result<T> {
    match result {
        Err(error) if db::is_unique_violation(&error) && is_document_number_clash(&error) => {
            invalid!(number => format!("{number} was just taken by another {noun}. Save again."));
        }
        other => other,
    }
}

/// The database names the violated index in the error's message (`unique constraint
/// "purchase_orders_company_id_number_unique"`).
fn is_document_number_clash(error: &laravel::Error) -> bool {
    format!("{error:#}").contains("_company_id_number_unique")
}

fn prefix_length(key: &str) -> laravel::Result<i32> {
    i32::try_from(key.chars().count()).map_err(|_| laravel::Error::msg("The SKU prefix is too long."))
}

// ---------------------------------------------------------------------------------------------
// Document numbers (Sprint 13)
// ---------------------------------------------------------------------------------------------

/// A kind of document that takes a number from [`next`], such as purchase orders (`PO`).
#[derive(Debug, PartialEq, Eq)]
pub struct DocumentType {
    /// 1 to 8 capital letters, as documents pass it to [`next`] and the settings store it.
    pub code: &'static str,
    /// What Settings → Company calls the type.
    pub label: &'static str,
    /// The prefix pattern until the company edits it: the code and `{yy}` (`PO2600001`).
    pub default_prefix: &'static str,
}

/// Every document type that takes a number, registered before its document exists so numbering
/// can be set up before go-live (decided 2026-12-10). A new document type adds its line here.
pub const DOCUMENT_TYPES: &[DocumentType] = &[
    DocumentType {
        code: "PO",
        label: "Purchase orders",
        default_prefix: "PO{yy}",
    },
    DocumentType {
        code: "REQ",
        label: "Requisitions",
        default_prefix: "REQ{yy}",
    },
    DocumentType {
        code: "RCPT",
        label: "Receipts",
        default_prefix: "RCPT{yy}",
    },
    DocumentType {
        code: "PAY",
        label: "Supplier payments",
        default_prefix: "PAY{yy}",
    },
    // A confirmed quotation keeps its number as the sales order.
    DocumentType {
        code: "QT",
        label: "Quotations and sales orders",
        default_prefix: "QT{yy}",
    },
    DocumentType {
        code: "IT",
        label: "Transfers between companies",
        default_prefix: "IT{yy}",
    },
    DocumentType {
        code: "RCV",
        label: "Customer payments",
        default_prefix: "RCV{yy}",
    },
    DocumentType {
        code: "MO",
        label: "Manufacturing orders",
        default_prefix: "MO{yy}",
    },
];

/// The digits a document number is padded to until the company edits it.
pub const DEFAULT_DOCUMENT_PADDING: i16 = 5;

/// The registered document type with exactly this code.
pub fn document_type(code: &str) -> Option<&'static DocumentType> {
    DOCUMENT_TYPES.iter().find(|document| document.code == code)
}

fn registered(code: &str) -> laravel::Result<&'static DocumentType> {
    document_type(code).ok_or_else(|| laravel::Error::msg(format!("{code:?} is not a registered document type.")))
}

/// How a company numbers one document type: the prefix pattern and the digits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentFormat {
    pub prefix: String,
    pub padding: i16,
}

impl DocumentType {
    pub fn default_format(&self) -> DocumentFormat {
        DocumentFormat {
            prefix: self.default_prefix.to_owned(),
            padding: DEFAULT_DOCUMENT_PADDING,
        }
    }
}

impl From<&DocumentNumberFormat> for DocumentFormat {
    fn from(row: &DocumentNumberFormat) -> Self {
        DocumentFormat {
            prefix: row.prefix.clone(),
            padding: row.padding,
        }
    }
}

/// The company's format for a registered document type (its edited row, or the default).
pub async fn document_format(company: &Company, code: &str) -> laravel::Result<DocumentFormat> {
    let document = registered(code)?;
    let row = DocumentNumberFormat::query()
        .filter(DocumentNumberFormat::company_id.eq(company.id) & DocumentNumberFormat::code.eq(code))
        .first()
        .await?;
    Ok(row
        .as_ref()
        .map_or_else(|| document.default_format(), DocumentFormat::from))
}

async fn format_rows(company: &Company) -> laravel::Result<Vec<DocumentNumberFormat>> {
    DocumentNumberFormat::query()
        .filter(DocumentNumberFormat::company_id.eq(company.id))
        .get()
        .await
}

fn format_of(document: &DocumentType, rows: &[DocumentNumberFormat]) -> DocumentFormat {
    rows.iter()
        .find(|row| row.code == document.code)
        .map_or_else(|| document.default_format(), DocumentFormat::from)
}

/// Hands out the company's next number for the registered document type `code`, such as
/// `PO2600001`: the company's pattern (or the type's default) filled in with its local date (UTC
/// when its timezone is invalid), then the number padded to its digits.
///
/// One statement creates or bumps the company's counter for the filled-in prefix and returns the
/// number, so two saves at the same moment can't get the same number. Call it inside the
/// transaction that saves the document: the counter row stays locked until that transaction
/// ends, and a save that rolls back gives its number back. The count starts again when the
/// filled-in prefix changes (each year with `{yy}`), and a prefix used before continues where it
/// stopped, so numbers of different prefixes can interleave in time (a late document saved on
/// 1 January in last year's local date, a pattern switched back): harmless, each prefix's numbers
/// stay unique. Numbers are unique per company, never across companies. An unregistered code is
/// an error.
///
/// Lock order for documents (Sprint 14 on): call `next` inside the document's transaction, before
/// or after locking the document's own rows, and never hold `FOR UPDATE` on the company row there
/// (it blocks the `FOR KEY SHARE` every foreign key check to `companies` takes); settings saves
/// lock it with [`lock_company_settings`]. Two different patterns can rarely print the same text
/// (`PO{yy}` at 7 digits gives `PO260600001`, as does `PO{yy}{month}` in June at 5), so every
/// document table needs a unique `(company_id, number)` index, and its save turns that violation
/// into the number field's error, like [`explain_taken_sku`].
pub async fn next(company: &Company, code: &str) -> laravel::Result<String> {
    let format = document_format(company, code).await?;
    let prefix = fill_prefix(&format.prefix, company_today(company));
    let key = prefix.to_lowercase();
    let company_id = company.id;
    let now = laravel::now().timestamp();

    let issued = db::query!(
        "INSERT INTO document_sequences (company_id, prefix, next_number, created_at, updated_at) \
         VALUES ({company_id}, {key}, 2, {now}, {now}) \
         ON CONFLICT (company_id, prefix) DO UPDATE \
         SET next_number = document_sequences.next_number + 1, updated_at = excluded.updated_at \
         RETURNING next_number - 1 AS number"
    )
    .insert_returning_as::<Issued>()
    .await?
    .ok_or_else(|| laravel::Error::msg("The document sequence returned no number."))?;

    Ok(format_number(&prefix, issued.number, format.padding))
}

async fn document_counter(company: &Company, key: &str) -> laravel::Result<i64> {
    let company_id = company.id;
    Ok(
        db::query!("SELECT next_number FROM document_sequences WHERE company_id = {company_id} AND prefix = {key}")
            .scalar::<i64>()
            .await?
            .unwrap_or(1),
    )
}

/// The number [`next`] would hand out now for `code`, without taking it (Settings → Company's
/// Next number field).
pub async fn peek_document_number(company: &Company, code: &str) -> laravel::Result<i64> {
    let format = document_format(company, code).await?;
    document_counter(
        company,
        &fill_prefix(&format.prefix, company_today(company)).to_lowercase(),
    )
    .await
}

/// The document number [`next`] would hand out now, without taking it ("PO2600042"). Another
/// save may take it first.
pub async fn peek_document(company: &Company, code: &str) -> laravel::Result<String> {
    let format = document_format(company, code).await?;
    let prefix = fill_prefix(&format.prefix, company_today(company));
    let number = document_counter(company, &prefix.to_lowercase()).await?;
    Ok(format_number(&prefix, number, format.padding))
}

/// One row of Settings → Company's Document numbers card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentNumbering {
    pub code: &'static str,
    pub label: &'static str,
    /// The prefix pattern, such as `PO{yy}`.
    pub prefix: String,
    pub padding: i16,
    /// The number the next document gets with today's filled-in prefix.
    pub next_number: i64,
    /// That next document's number, such as `PO2600042`.
    pub next: String,
}

/// Every registered document type with the company's pattern, digits and next number, in
/// [`DOCUMENT_TYPES`] order.
pub async fn document_numberings(company: &Company) -> laravel::Result<Vec<DocumentNumbering>> {
    let rows = format_rows(company).await?;
    let today = company_today(company);
    let mut numberings = Vec::with_capacity(DOCUMENT_TYPES.len());
    for document in DOCUMENT_TYPES {
        let format = format_of(document, &rows);
        let prefix = fill_prefix(&format.prefix, today);
        let next_number = document_counter(company, &prefix.to_lowercase()).await?;
        numberings.push(DocumentNumbering {
            code: document.code,
            label: document.label,
            next: format_number(&prefix, next_number, format.padding),
            prefix: format.prefix,
            padding: format.padding,
            next_number,
        });
    }
    Ok(numberings)
}

/// A changed row of the Document numbers card: `None` leaves that value as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentNumberChange {
    pub code: String,
    pub prefix: Option<String>,
    pub padding: Option<i16>,
    /// The next number for the prefix the row fills in today once saved.
    pub next_number: Option<i64>,
}

/// One registered type in a save: its format before and after, and the change asking for it.
struct Planned<'a> {
    document: &'static DocumentType,
    old: DocumentFormat,
    new: DocumentFormat,
    change: Option<&'a DocumentNumberChange>,
    /// The new pattern filled in for today.
    prefix: String,
}

/// Saves Settings → Company's Document numbers card: each changed type's pattern, digits and
/// next number. Call it inside the settings save's `audit::transaction` (it locks the company
/// row), with `company` the company being edited (from the route, never from input).
///
/// Refused, every problem at once, on `document_numbers.{CODE}.prefix`, `.padding` and
/// `.next_number` (`document_numbers` for an unknown or repeated code): the checks of
/// [`check_document_number_changes`] (the SKU prefix rules, 1 to 10 digits, a next number of 1 to 999,999,999), then at
/// least the current next number of the prefix the type fills in today with its new pattern
/// ("PO2600011 may already be used. Pick 12 or more."), and a changed prefix filling in the same
/// text as another type's today, or that text followed only by digits, or the other way round
/// (`PO-` and `PO-{yy}` could both print `PO-2600001`): "Already used by Requisitions.". Nothing is saved when refused.
///
/// History on the company, merging into the settings save's one entry (company's own Audit log
/// only): "PO number prefix: PO{yy} → PO/{yy}/", "PO number digits: 5 → 4", "Next PO number:
/// 12 → 100". Unchanged values write nothing, and a type left on its default gets no row.
pub async fn save_document_numbers(company: &Company, changes: &[DocumentNumberChange]) -> laravel::Result<()> {
    let mut errors = InvalidInput::new();
    check_document_number_changes(changes, &mut errors);
    if !errors.is_empty() {
        return Err(errors.into());
    }

    audit::transaction(async || {
        lock_company_settings(company).await?;
        let rows = format_rows(company).await?;
        let today = company_today(company);
        let planned: Vec<Planned> = DOCUMENT_TYPES
            .iter()
            .map(|document| {
                let old = format_of(document, &rows);
                let change = changes.iter().find(|change| change.code == document.code);
                let new = DocumentFormat {
                    prefix: change
                        .and_then(|change| change.prefix.clone())
                        .unwrap_or_else(|| old.prefix.clone()),
                    padding: change.and_then(|change| change.padding).unwrap_or(old.padding),
                };
                let prefix = fill_prefix(&new.prefix, today);
                Planned {
                    document,
                    old,
                    new,
                    change,
                    prefix,
                }
            })
            .collect();

        let mut errors = InvalidInput::new();
        for plan in planned.iter().filter(|plan| plan.new.prefix != plan.old.prefix) {
            let key = plan.prefix.to_lowercase();
            if let Some(other) = planned.iter().find(|other| {
                other.document != plan.document && prefixes_can_read_alike(&key, &other.prefix.to_lowercase())
            }) {
                errors.add(
                    document_field(plan.document.code, "prefix"),
                    format!("Already used by {}.", other.document.label),
                );
            }
        }

        let mut counters = Vec::new();
        for plan in &planned {
            let Some(number) = plan.change.and_then(|change| change.next_number) else {
                continue;
            };
            let current = lock_document_counter(company, &plan.prefix.to_lowercase()).await?;
            if number < current {
                let used = format_number(&plan.prefix, current - 1, plan.new.padding);
                let message = if current > NEXT_NUMBER_MAX {
                    format!("{used} may already be used, and the next number can't go past 999,999,999.")
                } else {
                    format!("{used} may already be used. Pick {current} or more.")
                };
                errors.add(document_field(plan.document.code, "next_number"), message);
            }
            counters.push((plan.document.code, current, number));
        }
        if !errors.is_empty() {
            return Err(errors.into());
        }

        let record = company.audit_record().await?;
        for plan in &planned {
            let code = plan.document.code;
            if plan.new != plan.old {
                match rows.iter().find(|row| row.code == code) {
                    Some(row) => {
                        let mut row = row.clone();
                        update!(row {
                            prefix: plan.new.prefix.clone(),
                            padding: plan.new.padding,
                        })
                        .await?;
                    }
                    None => {
                        create!(DocumentNumberFormat {
                            company_id: company.id,
                            code,
                            prefix: plan.new.prefix.clone(),
                            padding: plan.new.padding,
                        })
                        .await?;
                    }
                }
                audit::change(
                    record.clone(),
                    "updated",
                    &format!("{code} number prefix"),
                    Some(plan.old.prefix.clone()),
                    Some(plan.new.prefix.clone()),
                )
                .await?;
                audit::change(
                    record.clone(),
                    "updated",
                    &format!("{code} number digits"),
                    Some(plan.old.padding.to_string()),
                    Some(plan.new.padding.to_string()),
                )
                .await?;
            }
            if let Some(&(_, current, number)) = counters.iter().find(|(counted, ..)| *counted == code)
                && number != current
            {
                let (company_id, key, now) = (company.id, plan.prefix.to_lowercase(), laravel::now().timestamp());
                db::query!(
                    "UPDATE document_sequences SET next_number = {number}, updated_at = {now} \
                     WHERE company_id = {company_id} AND prefix = {key}"
                )
                .update()
                .await?;
                audit::change(
                    record.clone(),
                    "updated",
                    &format!("Next {code} number"),
                    Some(current.to_string()),
                    Some(number.to_string()),
                )
                .await?;
            }
        }
        Ok(())
    })
    .await
}

/// Whether numbers of two filled-in prefixes (lowercase) could print the same text: equal, or one
/// is the other followed only by digits (`po-` with 2600001 and `po-26` with 00001 both give
/// `PO-2600001`).
fn prefixes_can_read_alike(a: &str, b: &str) -> bool {
    let followed_by_digits = |long: &str, short: &str| {
        long.strip_prefix(short)
            .is_some_and(|rest| rest.bytes().all(|byte| byte.is_ascii_digit()))
    };
    followed_by_digits(a, b) || followed_by_digits(b, a)
}

fn document_field(code: &str, field: &str) -> String {
    format!("document_numbers.{code}.{field}")
}

/// The checks of a Document numbers save that need no database, added to `errors` so a settings
/// save can run them with its other checks before its transaction and report every problem at
/// once; [`save_document_numbers`] runs them again as a guard. An unknown or repeated code is
/// refused on `document_numbers` (never a key built from the client's code). Callers cap the list
/// at `DOCUMENT_TYPES.len()` rows and validate each code against the registry in their input
/// struct first; this is the last guard.
pub fn check_document_number_changes(changes: &[DocumentNumberChange], errors: &mut InvalidInput) {
    let mut seen = HashSet::new();
    for change in changes {
        let Some(document) = document_type(&change.code) else {
            errors.add("document_numbers", "Unknown document type.");
            continue;
        };
        let code = document.code;
        if !seen.insert(code) {
            errors.add("document_numbers", "Send each document type once.");
            continue;
        }
        if let Some(prefix) = &change.prefix
            && let Some(message) = check_prefix_pattern(prefix)
        {
            errors.add(document_field(code, "prefix"), message);
        }
        if let Some(padding) = change.padding
            && !PADDING_DIGITS.contains(&padding)
        {
            errors.add(document_field(code, "padding"), "Pick from 1 to 10 digits.");
        }
        if let Some(number) = change.next_number
            && !(1..=NEXT_NUMBER_MAX).contains(&number)
        {
            errors.add(
                document_field(code, "next_number"),
                "Pick a number from 1 to 999,999,999.",
            );
        }
    }
}

/// Locks the company row for a Settings → Company save (`FOR NO KEY UPDATE`), so two saves of
/// its settings run one after the other. Every settings save takes this lock, never
/// `lock_for_update` (`FOR UPDATE`): that one also blocks the `FOR KEY SHARE` lock each insert
/// referencing the company takes for its foreign key check, so a document saved meanwhile (a
/// new counter row from [`next`], then its own row) could deadlock with the settings save.
pub async fn lock_company_settings(company: &Company) -> laravel::Result<()> {
    let id = company.id;
    db::query!("select id from companies where id = {id} for no key update")
        .scalar::<i64>()
        .await?
        .ok_or_else(|| laravel::Error::msg("The company to lock is gone."))?;
    Ok(())
}

/// How the `2026_12_15` migration turned an old counter row (`code`, `year`) into its prefix: the
/// code's default `{CODE}{yy}` filled in for that year, lowercase (`PO`, 2026 → `po26`). Frozen
/// with that migration; a test keeps it equal to [`fill_prefix`] of the defaults.
pub const LEGACY_COUNTER_PREFIX_SQL: &str = "lower(code) || lpad((year % 100)::text, 2, '0')";

/// Locks the company's counter for `key` (creating it at 1) and returns its next number, so a
/// document saved meanwhile waits until the settings save ends.
async fn lock_document_counter(company: &Company, key: &str) -> laravel::Result<i64> {
    let (company_id, now) = (company.id, laravel::now().timestamp());
    db::query!(
        "INSERT INTO document_sequences (company_id, prefix, next_number, created_at, updated_at) \
         VALUES ({company_id}, {key}, 1, {now}, {now}) ON CONFLICT (company_id, prefix) DO NOTHING"
    )
    .statement()
    .await?;
    db::query!(
        "SELECT next_number FROM document_sequences WHERE company_id = {company_id} AND prefix = {key} FOR UPDATE"
    )
    .scalar::<i64>()
    .await?
    .ok_or_else(|| laravel::Error::msg("The document sequence has no row."))
}
