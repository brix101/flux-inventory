//! The live totals of a PO being edited (JSON, decided 2026-12-10): the same calculation as Save
//! (`purchasing::totals`), so the page never adds up money. Nothing is saved.

use laravel::auth::Authenticated;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use serde::Serialize;

use crate::access::Permission;
use crate::http::handlers::purchase_orders::amount_fits;
use crate::models::{Company, CompanyPolicy, User};
use crate::purchasing;

/// The lines as they stand in the form, half typed ones included: lenient, so one unfinished line
/// doesn't hide the others' totals.
#[laravel::input]
#[validate(authenticated)]
pub struct TotalsPreview {
    #[validate(bail, max_items(200))]
    lines: Vec<PreviewLine>,
}

#[laravel::input]
pub struct PreviewLine {
    #[validate(max_length(40))]
    quantity: Option<String>,
    #[validate(max_length(40))]
    unit_price: Option<String>,
}

/// `PurchaseOrderTotals` in `types/purchasing.ts`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    /// Each line's total, in the order sent; `null` for a line Save would refuse.
    lines: Vec<Option<Decimal>>,
    /// The sum of the lines that have a total; `null` when it wouldn't fit.
    untaxed_total: Option<Decimal>,
    total: Option<Decimal>,
}

/// For someone writing POs (`purchase-orders:create` or `:edit`); throttled 60 a minute.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(preview): Valid<TotalsPreview>,
) -> laravel::Result<Response> {
    let can = async |permission: Permission| user.can(CompanyPolicy::allows, (&company, &permission)).await;
    let writes = can(Permission::PurchaseOrdersCreate).await? || can(Permission::PurchaseOrdersEdit).await?;
    laravel::abort_unless(writes, 403)?;

    let parsed: Vec<Option<(Decimal, Decimal)>> = preview
        .lines
        .iter()
        .map(|line| {
            let quantity = number(line.quantity.as_deref(), 3, 100_000_000_000)?;
            let unit_price = number(line.unit_price.as_deref(), 4, 10_000_000_000)?;
            (quantity > Decimal::default()).then_some((quantity, unit_price))
        })
        .collect();
    let totals = purchasing::totals(parsed.iter().flatten().map(|(quantity, price)| (quantity, price)));
    let mut line_totals = totals.lines.into_iter();
    let lines: Vec<Option<Decimal>> = parsed
        .iter()
        .map(|line| line.as_ref().and_then(|_| line_totals.next()).filter(amount_fits))
        .collect();
    let fits = lines
        .iter()
        .zip(&parsed)
        .all(|(total, line)| line.is_none() || total.is_some())
        && amount_fits(&totals.total);

    Ok(Json(Totals {
        lines,
        untaxed_total: fits.then_some(totals.untaxed_total),
        total: fits.then_some(totals.total),
    })
    .with_header("cache-control", "private, no-store"))
}

/// A decimal Save would accept: what the `decimal(0, scale)` rule takes (digits with an optional
/// sign and point, at most `scale` written decimals, never an exponent), 0 or more, below `limit`.
/// `TrimStrings` trims both requests the same way before this runs.
fn number(text: Option<&str>, scale: usize, limit: i64) -> Option<Decimal> {
    let text = text?.trim();
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (integer, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if (integer.is_empty() && fraction.is_empty()) || !digits(integer) || !digits(fraction) || fraction.len() > scale {
        return None;
    }
    let value: Decimal = text.parse().ok()?;
    (value >= Decimal::default() && value < Decimal::from(limit)).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numbers_save_would_take_count() {
        let text = |value: &str, scale: usize| number(Some(value), scale, 10).map(|d| d.to_string());
        assert_eq!(number(Some("12.5"), 4, 10), None);
        assert_eq!(text("1.5", 4), Some("1.5".to_owned()));
        assert_eq!(number(Some("1.23456"), 4, 10), None);
        assert_eq!(
            number(Some("1.2300"), 3, 10),
            None,
            "written decimals count, as in the rule"
        );
        assert_eq!(number(Some("-1"), 4, 10), None);
        assert_eq!(number(Some("abc"), 4, 10), None);
        assert_eq!(number(Some(""), 4, 10), None);
        assert_eq!(number(Some("."), 4, 10), None);
        assert_eq!(number(None, 4, 10), None);
        for exponent in ["1e3", "2E0", "1e-2", "1.5e1", "+1e0"] {
            assert_eq!(number(Some(exponent), 4, 10), None, "{exponent}");
        }
        for odd in ["0x1", "1_0", "1,5", "1 000", "\u{FF11}", "NaN", "inf"] {
            assert_eq!(number(Some(odd), 4, 10), None, "{odd}");
        }
    }
}
