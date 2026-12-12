//! Purchase order arithmetic and lookups (Sprint 14): line totals and the PO total, a supplier's
//! price for a product, the expected date, and what a product has on order (still to receive)
//! and has been bought (purchased). The server calculates every total; totals a client sends are
//! never read. Sprint 15 adds receiving's arithmetic (the over-receipt cap, a line in the stock
//! unit and its cost per stock unit) and when a PO is late.

use std::collections::HashMap;

use laravel::db;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::models::{Company, CompanyProduct, PoState, Product, PurchaseOrder, SupplierPrice, Unit};
use crate::money::round_half_up;
use crate::numbering;

/// "[SKU] Name", or the name alone without a SKU: how PO lines and receipts name a product
/// (`lib/product-label.ts` mirrors it).
pub fn product_label(sku: &str, name: &str) -> String {
    match sku.trim() {
        "" => name.to_owned(),
        sku => format!("[{sku}] {name}"),
    }
}

/// A line's total: quantity × unit price, rounded half up to centavos once (3 × 0.3333 = 1.00).
pub fn line_total(quantity: &Decimal, unit_price: &Decimal) -> Decimal {
    round_half_up(&(quantity * unit_price), 2)
}

/// A PO's totals from its lines' `(quantity, unit price)`: each line rounded once, then the
/// rounded lines summed (0.335 + 0.335 is 0.34 + 0.34 = 0.68, not 0.67).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Totals {
    /// Each line's total, in the lines' order.
    pub lines: Vec<Decimal>,
    pub untaxed_total: Decimal,
    /// Equal to the untaxed total until taxes (Sprint 16).
    pub total: Decimal,
}

pub fn totals<'a>(lines: impl IntoIterator<Item = (&'a Decimal, &'a Decimal)>) -> Totals {
    let lines: Vec<Decimal> = lines
        .into_iter()
        .map(|(quantity, unit_price)| line_total(quantity, unit_price))
        .collect();
    let untaxed_total = lines
        .iter()
        .fold(Decimal::default(), |sum, line| &sum + line)
        .with_scale(2);
    Totals {
        lines,
        total: untaxed_total.clone(),
        untaxed_total,
    }
}

// ---------------------------------------------------------------------------------------------
// Receiving and late POs (Sprint 15)
// ---------------------------------------------------------------------------------------------

/// The most a PO line may have received across all its receipts, in the line's unit: ordered ×
/// (1 + tolerance ÷ 100), cut (not rounded) to 3 decimals and compared exactly. 100 kg at 2% is
/// 102 kg; every line and unit gets the company's one tolerance (decided 2026-12-11).
pub fn receipt_cap(ordered: &Decimal, tolerance_percent: &Decimal) -> Decimal {
    let hundred = Decimal::from(100);
    // `with_scale` drops the digits past the scale, toward zero.
    (ordered * &(&hundred + tolerance_percent) / &hundred).with_scale(3)
}

/// A received quantity in the PO line's unit as one in the product's stock unit: quantity × the
/// line's saved `unit_factor` ÷ the stock unit's factor, rounded half up to 3 decimals (5 Box of
/// 100 is 500 pcs). A result of 0 is refused by the caller, on the line. Uses the PO line's saved
/// factor, unlike `Unit::to_stock`, so a unit's factor changed after ordering doesn't move it.
pub fn line_to_stock(quantity: &Decimal, unit_factor: &Decimal, stock_unit_factor: &Decimal) -> Decimal {
    round_half_up(&(quantity * unit_factor / stock_unit_factor), 3)
}

/// A PO line's unit price as a cost per stock unit: price × the stock unit's factor ÷ the line's
/// saved `unit_factor`, rounded half up to 4 decimals (250.00 a Box of 100 is 2.5000 a pcs). Uses
/// the PO line's saved factor, unlike `Unit::price_to_stock`.
pub fn cost_per_stock_unit(unit_price: &Decimal, unit_factor: &Decimal, stock_unit_factor: &Decimal) -> Decimal {
    round_half_up(&(unit_price * stock_unit_factor / unit_factor), 4)
}

/// Whether a PO in `state` expected on `expected_date` is late on `today` (the company's local
/// date): approved or partially received, with an expected date before today. Drafts, POs waiting
/// for approval, received and cancelled ones never are.
pub fn is_late(state: PoState, expected_date: Option<Date>, today: Date) -> bool {
    days_late(state, expected_date, today).is_some()
}

/// How many days late a PO is on `today` ("Late by 3 days"), or `None` when it isn't late
/// ([`is_late`]).
pub fn days_late(state: PoState, expected_date: Option<Date>, today: Date) -> Option<i64> {
    let expected = expected_date?;
    if !PoState::OPEN_FOR_RECEIPT.contains(&state) || expected >= today {
        return None;
    }
    let days = expected.until(today).ok()?.get_days();
    Some(i64::from(days))
}

/// How many days late the PO is today in the company's timezone (UTC when the zone is invalid,
/// like `export::timezone`), or `None` when it isn't late.
pub fn late_days(company: &Company, order: &PurchaseOrder) -> Option<i64> {
    days_late(order.state, order.expected_date, numbering::company_today(company))
}

/// The supplier price a company's new line uses, among one supplier's prices for one product:
/// the one in the company's currency, else the oldest other one (its unit and code still fill
/// in, never its price).
pub fn pick_price<'a>(prices: &'a [SupplierPrice], currency: &str) -> Option<&'a SupplierPrice> {
    prices
        .iter()
        .filter(|price| price.currency == currency)
        .min_by_key(|price| price.id)
        .or_else(|| prices.iter().min_by_key(|price| price.id))
}

/// The supplier's prices for the product, in any currency, oldest first.
pub async fn supplier_prices(supplier_id: i64, product_id: i64) -> laravel::Result<Vec<SupplierPrice>> {
    SupplierPrice::query()
        .filter(SupplierPrice::supplier_id.eq(supplier_id) & SupplierPrice::product_id.eq(product_id))
        .order_by(SupplierPrice::id)
        .get()
        .await
}

/// The supplier's prices for each of the products, in one query: by product id, oldest first.
pub async fn supplier_prices_of(
    supplier_id: i64,
    product_ids: impl IntoIterator<Item = i64>,
) -> laravel::Result<HashMap<i64, Vec<SupplierPrice>>> {
    let product_ids: Vec<i64> = product_ids.into_iter().collect();
    let mut by_product: HashMap<i64, Vec<SupplierPrice>> = HashMap::new();
    if product_ids.is_empty() {
        return Ok(by_product);
    }
    let prices = SupplierPrice::query()
        .filter(SupplierPrice::supplier_id.eq(supplier_id) & SupplierPrice::product_id.is_in(product_ids))
        .order_by(SupplierPrice::id)
        .get()
        .await?;
    for price in prices {
        by_product.entry(price.product_id).or_default().push(price);
    }
    Ok(by_product)
}

/// The unit a line takes without a supplier price: this company's purchase unit for the product,
/// else the product's.
pub async fn purchase_unit(company: &Company, product: &Product) -> laravel::Result<i64> {
    Ok(CompanyProduct::for_company(company.id, product.id)
        .await?
        .and_then(|settings| settings.purchase_unit_id)
        .unwrap_or(product.purchase_unit_id))
}

/// What a new PO line fills in for a supplier and product (`purchase_order_line_defaults`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineDefaults {
    /// The supplier price's unit, else this company's purchase unit, else the product's.
    pub unit_id: i64,
    pub supplier_code: Option<String>,
    /// Only from a supplier price in the company's currency (4 decimals); the buyer may change it
    /// in draft.
    #[serde(serialize_with = "serialize_optional_price")]
    pub unit_price: Option<Decimal>,
    /// The supplier price's minimum quantity, in `unit_id`: a hint only, the price still fills in
    /// below it ("Minimum 100 Box").
    #[serde(serialize_with = "serialize_optional_quantity")]
    pub min_quantity: Option<Decimal>,
    pub lead_time_days: Option<i32>,
}

fn serialize_optional_price<S: serde::Serializer>(price: &Option<Decimal>, serializer: S) -> Result<S::Ok, S::Error> {
    match price {
        Some(price) => serializer.serialize_str(&price.with_scale(4).to_string()),
        None => serializer.serialize_none(),
    }
}

fn serialize_optional_quantity<S: serde::Serializer>(
    quantity: &Option<Decimal>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match quantity {
        Some(quantity) => serializer.serialize_str(&quantity.with_scale(3).to_string()),
        None => serializer.serialize_none(),
    }
}

/// The defaults of a new line for `supplier_id` and `product` in `company`: unit, code and,
/// only in the company's currency, the price of [`pick_price`]; without a supplier price, the
/// company's purchase unit (else the product's) and nothing else.
pub async fn line_defaults(company: &Company, supplier_id: i64, product: &Product) -> laravel::Result<LineDefaults> {
    let prices = supplier_prices(supplier_id, product.id).await?;
    if let Some(price) = pick_price(&prices, &company.currency) {
        return Ok(LineDefaults {
            unit_id: price.unit_id,
            supplier_code: price.supplier_code.clone(),
            unit_price: (price.currency == company.currency).then(|| price.price.clone()),
            min_quantity: price.min_quantity.clone(),
            lead_time_days: price.lead_time_days,
        });
    }
    let unit_id = purchase_unit(company, product).await?;
    Ok(LineDefaults {
        unit_id,
        supplier_code: None,
        unit_price: None,
        min_quantity: None,
        lead_time_days: None,
    })
}

/// `today` + the longest of the lead times, or `None` when none is known.
pub fn expected_from(today: Date, lead_times: impl IntoIterator<Item = Option<i32>>) -> Option<Date> {
    let longest = lead_times.into_iter().flatten().max()?;
    Some(today.plus(i64::from(longest).days()))
}

/// A new PO's expected date when left empty: today in the company's timezone + the longest lead
/// time among its lines' supplier prices ([`pick_price`] for each product), or `None` when none
/// has one.
pub async fn expected_date(company: &Company, supplier_id: i64, product_ids: &[i64]) -> laravel::Result<Option<Date>> {
    if product_ids.is_empty() {
        return Ok(None);
    }
    let prices = supplier_prices_of(supplier_id, product_ids.iter().copied()).await?;
    let lead_times = prices
        .values()
        .map(|of_product| pick_price(of_product, &company.currency).and_then(|price| price.lead_time_days));
    Ok(expected_from(numbering::company_today(company), lead_times))
}

/// What the company still has to receive of the product, in its stock unit (3 decimals): on its
/// approved and partially received POs, ordered − received per line (never below 0), converted
/// with each line's saved unit factor. What Forecast adds.
pub async fn still_to_receive(company_id: i64, product: &Product) -> laravel::Result<Decimal> {
    let states: Vec<&str> = PoState::OPEN_FOR_RECEIPT.map(PoState::key).to_vec();
    let product_id = product.id;
    let in_reference = db::query!(
        "SELECT coalesce(sum(greatest(l.quantity - l.received_quantity, 0) * l.unit_factor), 0) \
         FROM purchase_order_lines l JOIN purchase_orders po ON po.id = l.purchase_order_id \
         WHERE l.company_id = {company_id} AND l.product_id = {product_id} AND po.state IN ({...states})"
    )
    .scalar::<Decimal>()
    .await?
    .unwrap_or_default();
    in_stock_unit(&in_reference, product).await
}

/// How much of the product the company has bought, in its stock unit (3 decimals): the ordered
/// quantity on its POs approved in the last 12 months and not cancelled (drafts and POs waiting
/// for approval never count). The Purchased button on the product page.
pub async fn purchased(company_id: i64, product: &Product) -> laravel::Result<Decimal> {
    let states: Vec<&str> = PoState::APPROVED.map(PoState::key).to_vec();
    let product_id = product.id;
    let since = laravel::now().minus(12.months()).timestamp();
    let in_reference = db::query!(
        "SELECT coalesce(sum(l.quantity * l.unit_factor), 0) \
         FROM purchase_order_lines l JOIN purchase_orders po ON po.id = l.purchase_order_id \
         WHERE l.company_id = {company_id} AND l.product_id = {product_id} AND po.state IN ({...states}) \
         AND po.approved_at >= {since}"
    )
    .scalar::<Decimal>()
    .await?
    .unwrap_or_default();
    in_stock_unit(&in_reference, product).await
}

/// A quantity in the unit category's reference unit as one in the product's stock unit, rounded
/// half up to 3 decimals.
async fn in_stock_unit(in_reference: &Decimal, product: &Product) -> laravel::Result<Decimal> {
    let stock_unit = Unit::find_or_fail(product.stock_unit_id).await?;
    Ok(round_half_up(&(in_reference / &stock_unit.factor), 3))
}

/// The ids of the companies, other than `except`, with a PO line for the product: they use it
/// (the "also uses" confirm).
pub async fn companies_ordering_product(product_id: i64, except: i64) -> laravel::Result<Vec<i64>> {
    db::query!(
        "SELECT DISTINCT company_id FROM purchase_order_lines \
         WHERE product_id = {product_id} AND company_id <> {except}"
    )
    .select_as::<i64>()
    .await
}

/// The ids of the companies, other than `except`, with a PO for the supplier: they use the
/// contact (the "also uses" confirm).
pub async fn companies_ordering_from(supplier_id: i64, except: i64) -> laravel::Result<Vec<i64>> {
    db::query!(
        "SELECT DISTINCT company_id FROM purchase_orders \
         WHERE supplier_id = {supplier_id} AND company_id <> {except}"
    )
    .select_as::<i64>()
    .await
}

/// Whether the product is on any company's PO line: then its type and stock unit stay.
pub async fn is_ordered(product_id: i64) -> laravel::Result<bool> {
    Ok(
        db::query!("SELECT 1 FROM purchase_order_lines WHERE product_id = {product_id} LIMIT 1")
            .scalar::<i32>()
            .await?
            .is_some(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    #[test]
    fn a_line_rounds_half_up_once() {
        assert_eq!(line_total(&d("3"), &d("0.3333")), d("1.00"));
        assert_eq!(line_total(&d("1"), &d("0.335")).to_string(), "0.34");
        assert_eq!(line_total(&d("2.5"), &d("0.001")).to_string(), "0.00");
        assert_eq!(line_total(&d("1.5"), &d("0.003")).to_string(), "0.00");
        assert_eq!(line_total(&d("5"), &d("250")).to_string(), "1250.00");
    }

    #[test]
    fn the_total_sums_the_rounded_lines() {
        let (one, price) = (d("1"), d("0.335"));
        let totals = totals([(&one, &price), (&one, &price)]);
        assert_eq!(totals.lines, vec![d("0.34"), d("0.34")]);
        assert_eq!(totals.total.to_string(), "0.68");
        assert_eq!(totals.untaxed_total, totals.total);

        let none = totals_of_nothing();
        assert_eq!(none.total.to_string(), "0.00");
        assert!(none.lines.is_empty());
    }

    fn totals_of_nothing() -> Totals {
        totals(std::iter::empty())
    }

    #[test]
    fn the_receipt_cap_adds_the_tolerance_and_cuts_to_3_decimals() {
        assert_eq!(receipt_cap(&d("100"), &d("2")), d("102"));
        assert_eq!(receipt_cap(&d("100"), &d("2.00")).to_string(), "102.000");
        assert_eq!(receipt_cap(&d("10"), &d("0")).to_string(), "10.000");
        assert_eq!(receipt_cap(&d("10"), &d("100")), d("20"));
        // 3.333 × 1.025 = 3.416325: cut, never rounded up.
        assert_eq!(receipt_cap(&d("3.333"), &d("2.5")).to_string(), "3.416");
        // 3.333 × 1.0255 = 3.4179915: cut to 3.417, where rounding would give 3.418.
        assert_eq!(receipt_cap(&d("3.333"), &d("2.55")).to_string(), "3.417");
        // 0.999 × 1.0005 = 0.9994995: cut to 0.999.
        assert_eq!(receipt_cap(&d("0.999"), &d("0.05")).to_string(), "0.999");
        assert!(d("102.001") > receipt_cap(&d("100"), &d("2")));
    }

    #[test]
    fn a_received_line_converts_to_the_stock_unit_half_up() {
        // 5 Box of 100 is 500 pcs.
        assert_eq!(line_to_stock(&d("5"), &d("100"), &d("1")).to_string(), "500.000");
        // 1 g in kg (factor 0.001 against 1).
        assert_eq!(line_to_stock(&d("1"), &d("0.001"), &d("1")).to_string(), "0.001");
        assert_eq!(line_to_stock(&d("0.5"), &d("0.001"), &d("1")).to_string(), "0.001");
        assert_eq!(line_to_stock(&d("0.4"), &d("0.001"), &d("1")).to_string(), "0.000");
        // 1 pcs in Dozen (factor 12): 0.08333.. → 0.083; 2 pcs → 0.16666.. → 0.167.
        assert_eq!(line_to_stock(&d("1"), &d("1"), &d("12")).to_string(), "0.083");
        assert_eq!(line_to_stock(&d("2"), &d("1"), &d("12")).to_string(), "0.167");
        assert_eq!(line_to_stock(&d("6"), &d("1"), &d("12")).to_string(), "0.500");
    }

    #[test]
    fn a_unit_price_becomes_a_cost_per_stock_unit_half_up() {
        // 250.00 a Box of 100 is 2.5000 a pcs.
        assert_eq!(
            cost_per_stock_unit(&d("250.00"), &d("100"), &d("1")).to_string(),
            "2.5000"
        );
        assert_eq!(cost_per_stock_unit(&d("12"), &d("1"), &d("1")).to_string(), "12.0000");
        // 10.00 a Dozen is 0.83333.. a pcs → 0.8333; 1.00 a Box of 3 is 0.3333.
        assert_eq!(cost_per_stock_unit(&d("10"), &d("12"), &d("1")).to_string(), "0.8333");
        assert_eq!(cost_per_stock_unit(&d("1"), &d("3"), &d("1")).to_string(), "0.3333");
        // 0.00005 rounds half up to 0.0001.
        assert_eq!(
            cost_per_stock_unit(&d("0.005"), &d("100"), &d("1")).to_string(),
            "0.0001"
        );
        // 5.00 a g is 5,000.0000 a kg.
        assert_eq!(
            cost_per_stock_unit(&d("5"), &d("0.001"), &d("1")).to_string(),
            "5000.0000"
        );
        assert_eq!(cost_per_stock_unit(&d("0"), &d("100"), &d("1")).to_string(), "0.0000");
    }

    #[test]
    fn only_approved_and_partially_received_pos_past_their_date_are_late() {
        let today: Date = "2026-12-11".parse().unwrap();
        let yesterday = Some("2026-12-10".parse().unwrap());
        let last_month = Some("2026-11-11".parse().unwrap());
        assert!(is_late(PoState::Approved, yesterday, today));
        assert!(is_late(PoState::PartiallyReceived, yesterday, today));
        assert_eq!(days_late(PoState::Approved, yesterday, today), Some(1));
        assert_eq!(days_late(PoState::PartiallyReceived, last_month, today), Some(30));

        // Due today, tomorrow, or no date: not late.
        assert!(!is_late(PoState::Approved, Some(today), today));
        assert!(!is_late(PoState::Approved, Some("2026-12-12".parse().unwrap()), today));
        assert!(!is_late(PoState::Approved, None, today));

        for state in [
            PoState::Draft,
            PoState::ToApprove,
            PoState::Received,
            PoState::Cancelled,
        ] {
            assert!(!is_late(state, yesterday, today), "{state:?} is never late");
            assert_eq!(days_late(state, last_month, today), None);
        }
    }

    #[test]
    fn the_expected_date_adds_the_longest_lead_time() {
        let today: Date = "2026-12-30".parse().unwrap();
        assert_eq!(
            expected_from(today, [Some(3), None, Some(7)]),
            Some("2027-01-06".parse().unwrap())
        );
        assert_eq!(expected_from(today, [Some(0)]), Some(today));
        assert_eq!(expected_from(today, [None, None]), None);
        assert_eq!(expected_from(today, []), None);
    }
}
