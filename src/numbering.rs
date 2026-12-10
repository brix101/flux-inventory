use laravel::db;
use laravel::time::civil;
use laravel::validation::invalid;

use crate::audit::{self, Audited, Record};
use crate::export;
use crate::models::{Company, CompanyName};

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
                    "{} is past the maximum; rename that product's SKU first.",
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
        db::query!("UPDATE sku_sequences SET next_number = {number}, updated_at = {now} WHERE prefix = {key}")
            .update()
            .await?;
        let (old, new) = (Some(old.to_string()), Some(number.to_string()));
        audit::change(
            company.audit_record().await?,
            "updated",
            "Next SKU number",
            old.clone(),
            new.clone(),
        )
        .await?;
        for other in sharing(company).await? {
            let record = Record::new("company", other.id, &other.name, Some(other.id));
            audit::change(record, "updated", "Next SKU number", old.clone(), new.clone()).await?;
        }
        Ok(())
    })
    .await
}

/// The other companies whose pattern fills in (each in its own timezone) the same prefix as
/// `company`'s today, by name: they share its counter, which Settings → Company warns about. Pass
/// `company` with the pattern to compare (saved, or edited after `check_prefix_pattern`).
pub async fn companies_sharing_sku_prefix(company: &Company) -> laravel::Result<Vec<CompanyName>> {
    Ok(sharing(company).await?.into_iter().map(CompanyName::from).collect())
}

async fn sharing(company: &Company) -> laravel::Result<Vec<Company>> {
    let key = sku_prefix_today(company).to_lowercase();
    let others = Company::query()
        .filter(Company::id.ne(company.id))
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

fn prefix_length(key: &str) -> laravel::Result<i32> {
    i32::try_from(key.chars().count()).map_err(|_| laravel::Error::msg("The SKU prefix is too long."))
}
