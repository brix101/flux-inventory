//! Purchase order arithmetic and lookups (Sprint 14): line totals and the PO total, a supplier's
//! price for a product, the expected date, and what a product has on order (still to receive)
//! and has been bought (purchased). The server calculates every total; totals a client sends are
//! never read.

use std::collections::HashMap;

use laravel::db;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::models::{Company, CompanyProduct, PoState, Product, SupplierPrice, Unit};
use crate::money::round_half_up;
use crate::numbering;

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
