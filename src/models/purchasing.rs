use laravel::db::{Json, Value};
use laravel::model::{BelongsTo, HasMany, model};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::audit::{Audited, Format, ModelEvent, Record, current_company_id};
use crate::models::{Company, Partner, Product, Receipt, Unit};
use crate::money;

/// A supplier's price for a product (Odoo's vendor list): shared by every company, like the
/// product and the supplier, one per supplier, product and currency (decided 2026-12-10). It
/// fills in a new PO line's unit and code, and its price only in a company of that currency.
///
/// No relationships: it `belongs_to` its owner company only as a label, and a relationship would
/// make `scope_bindings` 404 it for other companies (see [`Product`]).
#[model(table = "supplier_products")]
pub struct SupplierPrice {
    pub id: i64,
    /// A contact with the Supplier role.
    pub supplier_id: i64,
    pub product_id: i64,
    /// The product's, copied so the database holds `unit_id` to it.
    pub unit_category_id: i64,
    /// The company it was added in: a label only a super admin changes.
    pub owner_company_id: i64,
    /// The supplier's own code for the product, up to 64 characters.
    pub supplier_code: Option<String>,
    /// Any unit of the product's unit category; the product's purchase unit by default.
    pub unit_id: i64,
    /// Per `unit_id`, in `currency` (4 decimals).
    pub price: Decimal,
    pub currency: String,
    /// A hint only: below it the price still fills in, with a note on the line.
    pub min_quantity: Option<Decimal>,
    /// Whole days, 0 to 365: a new PO's expected date is today + the longest of its lines'.
    pub lead_time_days: Option<i32>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl SupplierPrice {
    /// Its record type in the audit log: shared, on the product's page in every company, and
    /// hidden without `suppliers:view`.
    pub const RECORD_TYPE: &'static str = "supplier_price";
}

impl Audited for SupplierPrice {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("supplier_id", "Supplier"),
        ("supplier_code", "Supplier code"),
        ("unit_id", "Unit"),
        ("price", "Price"),
        ("min_quantity", "Minimum quantity"),
        ("lead_time_days", "Lead time (days)"),
        ("owner_company_id", "Owner"),
    ];

    /// The price with its currency, "USD 12.50": the same amount in another currency differs.
    const SHOWN_WITH: &'static [(&'static str, &'static str)] = &[("price", "currency")];

    fn shown_with(_column: &'static str, value: Value<'static>, with: &Value<'static>) -> Value<'static> {
        match (&value, with) {
            (Value::Decimal(Some(price)), Value::Text(Some(currency))) => {
                Value::Text(Some(format!("{currency} {}", money::price_text(price)).into()))
            }
            _ => value,
        }
    }

    /// Logged in the company it was edited from, listed in the owner's Audit log too, and shown
    /// on the product's page.
    async fn audit_record(&self) -> laravel::Result<Record> {
        let supplier = Partner::query()
            .filter(Partner::id.eq(self.supplier_id))
            .first()
            .await?;
        let label = supplier.map_or_else(|| format!("#{}", self.supplier_id), |supplier| supplier.name);
        Ok(
            Record::new(SupplierPrice::RECORD_TYPE, self.id, label, current_company_id())
                .owned_by(self.owner_company_id)
                .on("product", self.product_id),
        )
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match (column, value) {
            ("supplier_id", _) => partner_name(value, format).await,
            ("unit_id", _) => unit_name(value, format).await,
            ("owner_company_id", _) => Company::display_name(value, format).await,
            ("price", Value::Decimal(Some(price))) => Ok(Some(money::price_text(price))),
            ("min_quantity", Value::Decimal(Some(quantity))) => Ok(Some(quantity.normalized().to_string())),
            _ => Ok(format.readable(value)),
        }
    }
}

/// Where a purchase order is: draft → to approve → approved → partially received → received
/// (Sprint 15), or cancelled, which is final (decided 2026-12-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PoState {
    Draft,
    /// Waiting for an approver: read-only.
    ToApprove,
    /// Supplier, lines and prices are locked; expected date and notes stay editable.
    Approved,
    PartiallyReceived,
    Received,
    Cancelled,
}

impl PoState {
    pub const ALL: [PoState; 6] = [
        PoState::Draft,
        PoState::ToApprove,
        PoState::Approved,
        PoState::PartiallyReceived,
        PoState::Received,
        PoState::Cancelled,
    ];

    /// The states whose lines are still to be received: what Forecast adds.
    pub const OPEN_FOR_RECEIPT: [PoState; 2] = [PoState::Approved, PoState::PartiallyReceived];

    /// The states of an approved, not cancelled PO: what Purchased counts.
    pub const APPROVED: [PoState; 3] = [PoState::Approved, PoState::PartiallyReceived, PoState::Received];

    /// The stored and serialized value ("to_approve"), also the list's filter and Group by key.
    pub fn key(self) -> &'static str {
        match self {
            PoState::Draft => "draft",
            PoState::ToApprove => "to_approve",
            PoState::Approved => "approved",
            PoState::PartiallyReceived => "partially_received",
            PoState::Received => "received",
            PoState::Cancelled => "cancelled",
        }
    }

    pub fn from_key(key: &str) -> Option<PoState> {
        PoState::ALL.into_iter().find(|state| state.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            PoState::Draft => "Draft",
            PoState::ToApprove => "To approve",
            PoState::Approved => "Approved",
            PoState::PartiallyReceived => "Partially received",
            PoState::Received => "Received",
            PoState::Cancelled => "Cancelled",
        }
    }
}

/// A company's purchase order. Never deleted: Cancel is final, so a number never disappears.
/// Every write locks the PO row first (`lock_for_update`) and re-checks its state under the lock;
/// nothing locks the company row (`numbering::next` runs in the same transaction).
#[model]
pub struct PurchaseOrder {
    pub id: i64,
    pub company_id: i64,
    /// `PO2600001`, from `numbering::next(&company, "PO")` on create; unique in the company.
    pub number: String,
    pub supplier_id: i64,
    #[default]
    pub state: PoState,
    pub expected_date: Option<Date>,
    pub notes: Option<String>,
    /// The sum of the rounded line totals (`purchasing::totals`); equal to `total` until taxes
    /// (Sprint 16).
    #[default]
    pub untaxed_total: Decimal,
    #[default]
    pub total: Decimal,
    /// The sum of the lines' rounded `line_tax` (`taxes::totals`, Sprint 17); 0 on POs from before
    /// taxes. `total` is `untaxed_total + tax_total`.
    #[default]
    pub tax_total: Decimal,
    pub created_by: Option<i64>,
    /// Everyone who changed the supplier or a line (added, removed, product, unit, quantity,
    /// price, description) since the last approval, the creator first: with the creator and the
    /// requester, they count as "own" for approval. Approving empties it.
    #[default]
    pub editor_ids: Json<Vec<i64>>,
    pub approved_at: Option<Timestamp>,
    /// The current approval request, open or decided.
    pub approval_id: Option<i64>,
    pub cancelled_by: Option<i64>,
    pub cancelled_at: Option<Timestamp>,
    pub cancel_reason: Option<String>,
    /// No backorder (Sprint 15): who set a partially received PO to received, and when; its
    /// history is the `po.closed` change.
    pub closed_by: Option<i64>,
    pub closed_at: Option<Timestamp>,
    /// The expected date the late notification went out for (Sprint 15): one per expected date,
    /// so a moved date that passes again notifies once more. Not tracked: setting it writes no
    /// history.
    pub late_notified_for: Option<Date>,
    /// The requisition it was made from by Create purchase orders (Sprint 17), if any.
    pub requisition_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
    #[has_many]
    pub lines: HasMany<PurchaseOrderLine>,
    #[has_many]
    pub receipts: HasMany<Receipt>,
}

impl PurchaseOrder {
    /// Its record type in the audit log, notes and notifications. Its entries (and its lines')
    /// are hidden without `purchase-orders:view`.
    pub const RECORD_TYPE: &'static str = "purchase_order";

    /// The document type `numbering::next` numbers it with.
    pub const NUMBER_CODE: &'static str = "PO";

    /// The most lines a PO may have.
    pub const MAX_LINES: usize = 200;

    /// The noun of a taken number's error: "PO2600004 was just taken by another purchase order."
    pub const NOUN: &'static str = "purchase order";
}

impl Audited for PurchaseOrder {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("number", "Number"),
        ("supplier_id", "Supplier"),
        ("state", "State"),
        ("expected_date", "Expected date"),
        ("notes", "Notes"),
        ("total", "Total"),
        ("cancel_reason", "Reason"),
    ];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new(
            PurchaseOrder::RECORD_TYPE,
            self.id,
            &self.number,
            Some(self.company_id),
        ))
    }

    /// A state change names the step: `po.cancelled`, `po.approval_requested`, `po.approved`.
    /// A return to draft (refused, withdrawn, reset) logs `updated`; the step that does it adds its
    /// own named change (`audit::change`) with the reason, which this entry merges into.
    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        if event != ModelEvent::Updated || !changed.contains(&"state") {
            return None;
        }
        match self.state {
            PoState::Cancelled => Some("po.cancelled"),
            PoState::ToApprove => Some("po.approval_requested"),
            PoState::Approved => Some("po.approved"),
            _ => None,
        }
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match (column, value) {
            ("supplier_id", _) => partner_name(value, format).await,
            ("state", _) => Ok(format
                .readable(value)
                .map(|key| PoState::from_key(&key).map_or(key, |state| state.label().to_owned()))),
            ("total", Value::Decimal(Some(total))) => Ok(Some(money::amount_text(total))),
            _ => Ok(format.readable(value)),
        }
    }
}

/// One line of a purchase order, in the line's unit and the company's currency.
#[model]
pub struct PurchaseOrderLine {
    pub id: i64,
    pub company_id: i64,
    pub purchase_order_id: i64,
    /// The order the lines show in, from 0.
    pub position: i32,
    pub product_id: i64,
    /// The product's, copied so the database holds `unit_id` to it.
    pub unit_category_id: i64,
    /// The product's name until edited.
    pub description: String,
    /// Copied from the supplier price.
    pub supplier_code: Option<String>,
    /// Above 0, 3 decimals, in `unit_id`.
    pub quantity: Decimal,
    /// Any unit of the product's unit category.
    pub unit_id: i64,
    /// The unit's factor copied with each save, so a later change to the unit never alters the line.
    pub unit_factor: Decimal,
    /// Per `unit_id` (4 decimals), 0 or more.
    pub unit_price: Decimal,
    /// `purchasing::line_total(quantity, unit_price)`, calculated by the server.
    pub line_total: Decimal,
    /// In `unit_id`, the sum of its receipt lines (Sprint 15); at most
    /// `purchasing::receipt_cap(quantity, the company's tolerance)`.
    #[default]
    pub received_quantity: Decimal,
    /// One of the company's taxes, or none (Sprint 17). Once any line uses a tax, the tax's rate
    /// and included flag never change (the app's rule, not the database's).
    pub tax_id: Option<i64>,
    /// The tax's rate in percent, copied with each save; set exactly when `tax_id` is.
    pub tax_rate: Option<Decimal>,
    /// Whether the price includes the tax, copied with each save; set exactly when `tax_id` is.
    pub tax_included: Option<bool>,
    /// The line without tax, from `taxes::line_amounts` (rounded half up once); `line_total` is
    /// with tax. Lines from before taxes have `line_untaxed = line_total`.
    #[default]
    pub line_untaxed: Decimal,
    /// The line's tax, from `taxes::line_amounts` (rounded half up once).
    #[default]
    pub line_tax: Decimal,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub purchase_order: BelongsTo<PurchaseOrder>,
    #[belongs_to]
    pub product: BelongsTo<Product>,
    #[belongs_to]
    pub unit: BelongsTo<Unit>,
}

impl PurchaseOrderLine {
    /// Its record type in the audit log, shown in its PO's History.
    pub const RECORD_TYPE: &'static str = "purchase_order_line";
}

impl Audited for PurchaseOrderLine {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("product_id", "Product"),
        ("description", "Description"),
        ("supplier_code", "Supplier code"),
        ("quantity", "Quantity"),
        ("unit_price", "Unit price"),
    ];

    /// The quantity with its unit, "5 Box of 100": `display` looks up the unit joined to it here.
    const SHOWN_WITH: &'static [(&'static str, &'static str)] = &[("quantity", "unit_id")];

    fn shown_with(_column: &'static str, value: Value<'static>, with: &Value<'static>) -> Value<'static> {
        quantity_joined_with_unit(value, with)
    }

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new(
            PurchaseOrderLine::RECORD_TYPE,
            self.id,
            &self.description,
            Some(self.company_id),
        )
        .on(PurchaseOrder::RECORD_TYPE, self.purchase_order_id))
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match (column, value) {
            ("product_id", _) => product_name(value, format).await,
            ("quantity", _) => quantity_with_unit(value, format).await,
            ("unit_price", Value::Decimal(Some(price))) => Ok(Some(money::price_text(price))),
            _ => Ok(format.readable(value)),
        }
    }
}

/// A document line's quantity joined with its unit id ("5 12") for History (`Audited::shown_with`
/// with `("quantity", "unit_id")`), named by [`quantity_with_unit`].
pub(crate) fn quantity_joined_with_unit(value: Value<'static>, with: &Value<'static>) -> Value<'static> {
    match (&value, with) {
        (Value::Decimal(Some(quantity)), Value::BigInteger(Some(unit_id))) => {
            Value::Text(Some(format!("{} {unit_id}", quantity.normalized()).into()))
        }
        _ => value,
    }
}

/// A quantity joined by [`quantity_joined_with_unit`] as History shows it: "5 Box of 100" (the
/// quantity alone when the unit is gone).
pub(crate) async fn quantity_with_unit(value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
    let Some(text) = format.readable(value) else {
        return Ok(None);
    };
    let Some((quantity, unit_id)) = text.split_once(' ') else {
        return Ok(Some(text));
    };
    let unit = match unit_id.parse::<i64>() {
        Ok(id) => Unit::query()
            .filter(Unit::id.eq(id))
            .first()
            .await?
            .map(|unit| unit.name),
        Err(_) => None,
    };
    Ok(Some(match unit {
        Some(unit) => format!("{quantity} {unit}"),
        None => quantity.to_owned(),
    }))
}

fn id_of(value: &Value<'static>, format: &Format) -> Option<i64> {
    format.readable(value).and_then(|id| id.parse::<i64>().ok())
}

pub(crate) async fn partner_name(value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
    let Some(id) = id_of(value, format) else {
        return Ok(None);
    };
    Ok(Some(
        Partner::query()
            .filter(Partner::id.eq(id))
            .first()
            .await?
            .map_or_else(|| format!("#{id}"), |partner| partner.name),
    ))
}

pub(crate) async fn product_name(value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
    let Some(id) = id_of(value, format) else {
        return Ok(None);
    };
    Ok(Some(
        Product::query()
            .filter(Product::id.eq(id))
            .first()
            .await?
            .map_or_else(|| format!("#{id}"), |product| product.name),
    ))
}

async fn unit_name(value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
    let Some(id) = id_of(value, format) else {
        return Ok(None);
    };
    Ok(Some(
        Unit::query()
            .filter(Unit::id.eq(id))
            .first()
            .await?
            .map_or_else(|| format!("#{id}"), |unit| unit.name),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_po_state_key_is_its_serialized_value() {
        for state in PoState::ALL {
            assert_eq!(serde_json::to_value(state).unwrap(), state.key());
            assert_eq!(PoState::from_key(state.key()), Some(state));
        }
        assert_eq!(PoState::from_key("Draft"), None);
    }
}
