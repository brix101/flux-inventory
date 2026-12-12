//! Receiving goods against purchase orders (Sprint 15).
//!
//! [`receive`], in one `audit::transaction`:
//! 1. locks the PO (`FOR UPDATE`, never the company row) and re-checks it is approved or partially
//!    received ([`refusal`]); [`receive_from_page`] also refuses when any line's received quantity
//!    differs from what the Receive page showed, so a page restored by Back, a retried post or two
//!    people receiving the same delivery never make a second receipt;
//! 2. checks the location (an active location of this company, locked `FOR SHARE` like the stock
//!    engine does) and every line: a line of this PO, once, a quantity of 0 or more (0 skips it)
//!    with at most 3 decimals, the line's total received within
//!    `purchasing::receipt_cap(ordered, company.receipt_tolerance)` (the tolerance read fresh), and
//!    a stock quantity (`purchasing::line_to_stock`) that isn't 0; errors on `lines.{i}.quantity`,
//!    and "Enter a quantity on at least one line." on `lines` when every quantity is empty or 0;
//! 3. takes the number (`numbering::next(&company, Receipt::NUMBER_CODE)`), creates the
//!    [`Receipt`] (`received_by` = `audit::actor_id()`, `received_at` = now);
//! 4. calls `stock::apply` once with every stocked line (`NewMove::receipt` at
//!    `purchasing::cost_per_stock_unit` of the PO line's price, source
//!    `(Receipt::SOURCE_TYPE, receipt.id)`), then creates the [`ReceiptLine`]s with their moves (a
//!    Service line gets no stock quantity, cost or move), in the PO's line order whatever order
//!    the lines were sent in;
//! 5. adds each quantity to its PO line's `received_quantity` and sets the PO to partially received,
//!    or received once every line has received at least its ordered quantity;
//! 6. writes one `po.received` entry on the PO (State, Receipt, Location, Reference, Lines received:
//!    "Hex bolt M8: 6 Box of 100; Washer M8: 10 pcs").
//!
//! Lock order: the PO, the location, then the stock engine's own order (locations, products,
//! settings rows, levels). The RCPT counter is the only document counter it takes.
//!
//! [`close_backorder`] (No backorder) locks a partially received PO, sets it received with
//! `closed_by`/`closed_at`, and writes `po.closed` (State, Not received); an approved PO with
//! nothing received is refused (it is cancelled instead).

use std::collections::{BTreeSet, HashMap};

use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::validation::{InvalidInput, invalid};

use crate::audit::{self, Audited};
use crate::models::{
    Company, Location, PoState, Product, ProductType, PurchaseOrder, PurchaseOrderLine, Receipt, ReceiptLine, Unit,
};
use crate::stock::{self, NewMove};
use crate::{notes, numbering, purchasing};

/// Quantities stop below this: `NUMERIC(14,3)` has 11 digits before the point.
const QUANTITY_LIMIT: i64 = 100_000_000_000;
/// Costs stop below this: `NUMERIC(14,4)` has 10 digits before the point.
const COST_LIMIT: i64 = 10_000_000_000;

/// What the Receive page sends, checked by the handler's input rules first and again by
/// [`receive`] under the PO lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveInput {
    /// An active location of the company; the page defaults to the main location.
    pub location_id: i64,
    /// The supplier's own reference, up to `Receipt::MAX_REFERENCE` characters.
    pub supplier_reference: Option<String>,
    pub notes: Option<String>,
    /// `(purchase order line id, quantity in the line's unit)`, in the page's order. Lines left
    /// empty or 0 are skipped; at least one must be above 0.
    pub lines: Vec<(i64, Decimal)>,
}

/// A line to receive, checked.
struct Receiving<'a> {
    line: &'a PurchaseOrderLine,
    quantity: Decimal,
    /// The stock quantity and cost per stock unit; None for a Service.
    stock: Option<(Decimal, Decimal)>,
}

/// What the Receive page showed as already received: each PO line's `received_quantity`, by line id.
pub type SeenReceived = HashMap<i64, Decimal>;

/// Why the PO can't take goods now, if it can't: only approved and partially received POs
/// do (a fully received one takes nothing more, even within the tolerance).
pub fn refusal(order: &PurchaseOrder) -> Option<String> {
    let number = &order.number;
    match order.state {
        state if PoState::OPEN_FOR_RECEIPT.contains(&state) => None,
        PoState::Received => Some(format!("{number} is already received.")),
        PoState::ToApprove => Some(format!("{number} is waiting for approval.")),
        state => Some(format!(
            "{number} is {}, so it can't be received.",
            state.label().to_lowercase()
        )),
    }
}

/// Receives from the Receive page: as [`receive`], refused on `state` unless every PO line's
/// received quantity is still what the page showed (`seen`).
pub async fn receive_from_page(
    company: &Company,
    order_id: i64,
    input: ReceiveInput,
    seen: &SeenReceived,
) -> laravel::Result<Receipt> {
    receive_checked(company, order_id, input, Some(seen)).await
}

/// Receives goods against the company's PO `order_id`, for code with no page to go stale (the
/// seeder); see the module comment. Returns the new receipt. Refusals are validation errors on
/// `state`, `location_id`, `supplier_reference`, `notes`, `lines` and `lines.{i}.quantity` (and
/// `number` when the number was just taken).
pub async fn receive(company: &Company, order_id: i64, input: ReceiveInput) -> laravel::Result<Receipt> {
    receive_checked(company, order_id, input, None).await
}

async fn receive_checked(
    company: &Company,
    order_id: i64,
    input: ReceiveInput,
    seen: Option<&SeenReceived>,
) -> laravel::Result<Receipt> {
    let reference = clean_text(input.supplier_reference.as_deref());
    let notes = clean_text(input.notes.as_deref());
    if reference.is_some_and(|text| text.chars().count() > Receipt::MAX_REFERENCE) {
        invalid!(supplier_reference => format!(
            "The supplier's reference may have at most {} characters.",
            Receipt::MAX_REFERENCE
        ));
    }
    if let Some(refusal) = reference.and_then(notes::refused_character) {
        invalid!(supplier_reference => refusal);
    }
    if let Some(refusal) = notes.and_then(notes::refused_character) {
        invalid!(notes => refusal);
    }
    if input.lines.len() > PurchaseOrder::MAX_LINES {
        invalid!(lines => format!("A receipt may have at most {} lines.", PurchaseOrder::MAX_LINES));
    }

    let mut number = None;
    // Boxed, like the engine call inside: the whole save is too deep for a 2 MB stack in debug
    // builds.
    let saved = Box::pin(audit::transaction(async || {
        let mut order = lock_order(company, order_id).await?;
        if let Some(reason) = refusal(&order) {
            invalid!(state => reason);
        }
        let mut lines = order_lines(&order).await?;
        // `updated_at` can't tell: a receipt changes it only when the state changes. A line the
        // page didn't send is left to `check_lines`.
        if let Some(seen) = seen
            && lines
                .iter()
                .any(|line| seen.get(&line.id).is_some_and(|seen| *seen != line.received_quantity))
        {
            invalid!(state => format!(
                "Someone received against {} since you opened this page. Reload to see it.",
                order.number
            ));
        }
        let location = active_location(company, input.location_id).await?;
        let products = products_of(&lines).await?;
        let units = units_of(&lines, &products).await?;
        let tolerance = Company::query()
            .filter(Company::id.eq(company.id))
            .first_or_fail()
            .await?
            .receipt_tolerance;

        let receiving = check_lines(&order, &lines, &products, &units, &tolerance, &input.lines)?;

        let given = number.insert(numbering::next(company, Receipt::NUMBER_CODE).await?);
        let receipt = create!(Receipt {
            company_id: company.id,
            number: given.as_str(),
            purchase_order_id: order.id,
            location_id: location.id,
            supplier_reference: reference,
            notes: notes,
            received_by: audit::actor_id(),
            received_at: laravel::now().timestamp(),
        })
        .await?;

        let moves: Vec<NewMove> = receiving
            .iter()
            .filter_map(|item| {
                let (quantity, cost) = item.stock.clone()?;
                let mut new = NewMove::receipt(item.line.product_id, location.id, quantity, Some(cost));
                new.source = Some((Receipt::SOURCE_TYPE, receipt.id));
                Some(new)
            })
            .collect();
        let mut written = Box::pin(stock::apply(company, moves))
            .await
            .map_err(on_receipt_fields)?
            .into_iter();

        let mut received: HashMap<i64, Decimal> = HashMap::new();
        let mut summary = Vec::with_capacity(receiving.len());
        for item in &receiving {
            let line = item.line;
            let stock_move = item
                .stock
                .as_ref()
                .map(|_| written.next().expect("a move per stocked line"));
            create!(ReceiptLine {
                company_id: company.id,
                receipt_id: receipt.id,
                purchase_order_id: order.id,
                purchase_order_line_id: line.id,
                product_id: line.product_id,
                quantity: item.quantity.with_scale(3),
                unit_id: line.unit_id,
                unit_factor: line.unit_factor.clone(),
                stock_quantity: item.stock.as_ref().map(|(quantity, _)| quantity.with_scale(3)),
                unit_cost: item.stock.as_ref().map(|(_, cost)| cost.with_scale(4)),
                stock_move_id: stock_move.as_ref().map(|stock_move| stock_move.id),
            })
            .await?;
            received.insert(line.id, item.quantity.clone());
            summary.push(quantity_text(line, &item.quantity, &units));
        }

        for line in &mut lines {
            if let Some(quantity) = received.get(&line.id) {
                let total = (&line.received_quantity + quantity).with_scale(3);
                update!(line {
                    received_quantity: total
                })
                .await?;
            }
        }
        let state = if lines.iter().all(|line| line.received_quantity >= line.quantity) {
            PoState::Received
        } else {
            PoState::PartiallyReceived
        };
        let before = order.state;
        if state != before {
            update!(order { state: state }).await?;
        }

        // State is written here too, not left to the model listener: the two merge into one
        // change in the entry, and the seeder (which runs without events) still logs it.
        let record = order.audit_record().await?;
        let names = Location::names_of(std::slice::from_ref(&location)).await?;
        let changes = [
            ("State", Some(before.label().to_owned()), Some(state.label().to_owned())),
            ("Receipt", None, Some(receipt.number.clone())),
            ("Location", None, names.get(&location.id).cloned()),
            ("Reference", None, receipt.supplier_reference.clone()),
            ("Lines received", None, Some(summary.join("; "))),
        ];
        for (field, old, new) in changes {
            audit::change(record.clone(), "po.received", field, old, new).await?;
        }
        Ok(receipt)
    }))
    .await;
    match &number {
        Some(number) => numbering::explain_taken_document_number(saved, number, Receipt::NOUN).await,
        None => saved,
    }
}

/// No backorder: closes the company's partially received PO `order_id` with what it received so
/// far. See the module comment.
pub async fn close_backorder(company: &Company, order_id: i64) -> laravel::Result<()> {
    audit::transaction(async || {
        let mut order = lock_order(company, order_id).await?;
        let number = order.number.clone();
        match order.state {
            PoState::PartiallyReceived => {}
            PoState::Approved => {
                invalid!(state => format!("{number} has received nothing yet. Cancel it instead."))
            }
            PoState::Received => invalid!(state => format!("{number} is already received.")),
            state => invalid!(state => format!(
                "{number} is {}, so it has no backorder to close.",
                state.label().to_lowercase()
            )),
        }
        let lines = order_lines(&order).await?;
        let products = products_of(&lines).await?;
        let units = units_of(&lines, &products).await?;
        let missing: Vec<String> = lines
            .iter()
            .filter(|line| line.received_quantity < line.quantity)
            .map(|line| quantity_text(line, &(&line.quantity - &line.received_quantity), &units))
            .collect();

        update!(order {
            state: PoState::Received,
            closed_by: audit::actor_id(),
            closed_at: Some(laravel::now().timestamp()),
        })
        .await?;
        let record = order.audit_record().await?;
        audit::change(
            record.clone(),
            "po.closed",
            "State",
            Some(PoState::PartiallyReceived.label().to_owned()),
            Some(PoState::Received.label().to_owned()),
        )
        .await?;
        audit::change(record, "po.closed", "Not received", None, Some(missing.join("; "))).await?;
        Ok(())
    })
    .await
}

async fn lock_order(company: &Company, order_id: i64) -> laravel::Result<PurchaseOrder> {
    PurchaseOrder::query()
        .filter(PurchaseOrder::id.eq(order_id) & PurchaseOrder::company_id.eq(company.id))
        .lock_for_update()
        .first_or_fail()
        .await
}

/// The company's location `id`, locked `FOR SHARE` (as the stock engine locks it, so a receipt
/// of Services only also keeps it from being archived meanwhile), refused unless active.
async fn active_location(company: &Company, id: i64) -> laravel::Result<Location> {
    let location = Location::query()
        .filter(Location::id.eq(id) & Location::company_id.eq(company.id))
        .shared_lock()
        .first()
        .await?;
    let Some(location) = location else {
        invalid!(location_id => "Pick a location of this company.");
    };
    if !location.active {
        let names = Location::names_of(std::slice::from_ref(&location)).await?;
        let name = names.get(&location.id).cloned().unwrap_or_default();
        invalid!(location_id => format!("{name} is archived."));
    }
    Ok(location)
}

async fn order_lines(order: &PurchaseOrder) -> laravel::Result<Vec<PurchaseOrderLine>> {
    PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(order.id) & PurchaseOrderLine::company_id.eq(order.company_id))
        .order_by(PurchaseOrderLine::position)
        .get()
        .await
}

async fn products_of(lines: &[PurchaseOrderLine]) -> laravel::Result<HashMap<i64, Product>> {
    let ids: BTreeSet<i64> = lines.iter().map(|line| line.product_id).collect();
    Ok(Product::query()
        .filter(Product::id.is_in(ids))
        .get()
        .await?
        .into_iter()
        .map(|product| (product.id, product))
        .collect())
}

/// The lines' units and the products' stock units, by id.
async fn units_of(
    lines: &[PurchaseOrderLine],
    products: &HashMap<i64, Product>,
) -> laravel::Result<HashMap<i64, Unit>> {
    let ids: BTreeSet<i64> = lines
        .iter()
        .map(|line| line.unit_id)
        .chain(products.values().map(|product| product.stock_unit_id))
        .collect();
    Ok(Unit::query()
        .filter(Unit::id.is_in(ids))
        .get()
        .await?
        .into_iter()
        .map(|unit| (unit.id, unit))
        .collect())
}

/// Checks every sent line against the locked PO's lines; all errors at once, keyed by the sent
/// index. The lines come back in the PO's line order.
fn check_lines<'a>(
    order: &PurchaseOrder,
    lines: &'a [PurchaseOrderLine],
    products: &HashMap<i64, Product>,
    units: &HashMap<i64, Unit>,
    tolerance: &Decimal,
    sent: &[(i64, Decimal)],
) -> laravel::Result<Vec<Receiving<'a>>> {
    let by_id: HashMap<i64, &PurchaseOrderLine> = lines.iter().map(|line| (line.id, line)).collect();
    let mut errors = InvalidInput::new();
    let mut seen = BTreeSet::new();
    let mut receiving = Vec::new();
    for (index, (line_id, quantity)) in sent.iter().enumerate() {
        let field = format!("lines.{index}.quantity");
        let Some(line) = by_id.get(line_id).copied() else {
            errors.add(field, format!("This line isn't on {}.", order.number));
            continue;
        };
        if !seen.insert(line.id) {
            errors.add(field, "This line is listed twice.");
            continue;
        }
        if *quantity < Decimal::default() {
            errors.add(field, "The quantity can't be negative.");
            continue;
        }
        if quantity.is_zero() {
            continue;
        }
        if quantity.normalized().fractional_digit_count() > 3 {
            errors.add(field, "The quantity may have at most 3 decimals.");
            continue;
        }
        // The running total too: `received_quantity` is NUMERIC(14,3), and a Service line has no
        // stock-engine check to stop it.
        if *quantity >= Decimal::from(QUANTITY_LIMIT)
            || &line.received_quantity + quantity >= Decimal::from(QUANTITY_LIMIT)
        {
            errors.add(field, "The quantity is too large.");
            continue;
        }
        let unit = units.get(&line.unit_id).map_or("", |unit| unit.name.as_str());
        let cap = purchasing::receipt_cap(&line.quantity, tolerance);
        if &line.received_quantity + quantity > cap {
            let ordered = line.quantity.normalized();
            let allowance = if tolerance.is_zero() {
                format!("{ordered} {unit} ordered")
            } else {
                format!("{ordered} {unit} ordered + {}%", tolerance.normalized())
            };
            let already = if line.received_quantity.is_zero() {
                String::new()
            } else {
                format!("; {} {unit} already received", line.received_quantity.normalized())
            };
            errors.add(
                field,
                format!(
                    "At most {} {unit} can be received ({allowance}){already}.",
                    cap.normalized()
                ),
            );
            continue;
        }

        let product = &products[&line.product_id];
        let stock = match product.product_type {
            ProductType::Service => None,
            _ => {
                let stock_unit = &units[&product.stock_unit_id];
                let stock_quantity = purchasing::line_to_stock(quantity, &line.unit_factor, &stock_unit.factor);
                if stock_quantity.is_zero() {
                    errors.add(
                        field,
                        format!(
                            "That is less than 0.001 {}, too little to put in stock.",
                            stock_unit.name
                        ),
                    );
                    continue;
                }
                if stock_quantity >= Decimal::from(QUANTITY_LIMIT) {
                    errors.add(field, "The quantity is too large.");
                    continue;
                }
                let cost = purchasing::cost_per_stock_unit(&line.unit_price, &line.unit_factor, &stock_unit.factor);
                if cost >= Decimal::from(COST_LIMIT) {
                    errors.add(
                        field,
                        format!("The cost per {} is too large to store.", stock_unit.name),
                    );
                    continue;
                }
                Some((stock_quantity, cost))
            }
        };
        receiving.push(Receiving {
            line,
            quantity: quantity.clone(),
            stock,
        });
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }
    if receiving.is_empty() {
        invalid!(lines => "Enter a quantity on at least one line.");
    }
    receiving.sort_by_key(|item| (item.line.position, item.line.id));
    Ok(receiving)
}

/// The stock engine's refusals under the receipt's fields: a location problem on `location_id`,
/// anything else (which no single line field can name) on `lines`.
fn on_receipt_fields(error: laravel::Error) -> laravel::Error {
    let Some(invalid) = error.downcast_ref::<InvalidInput>() else {
        return error;
    };
    let mut renamed = InvalidInput::new();
    for (field, messages) in invalid.errors() {
        let to = match field.as_str() {
            "to_location_id" | "from_location_id" => "location_id",
            _ => "lines",
        };
        for message in messages {
            renamed.add(to, message);
        }
    }
    renamed.into()
}

/// "Hex bolt M8: 6 Box of 100".
fn quantity_text(line: &PurchaseOrderLine, quantity: &Decimal, units: &HashMap<i64, Unit>) -> String {
    let unit = units.get(&line.unit_id).map_or("", |unit| unit.name.as_str());
    format!("{}: {} {unit}", line.description, quantity.normalized())
}

fn clean_text(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}
