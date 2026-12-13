use laravel::db::{Json, Value};
use laravel::model::{BelongsTo, HasMany, model};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::audit::{Audited, Format, ModelEvent, Record};
use crate::models::purchasing;
use crate::models::{Company, Partner, Product, PurchaseOrderLine, Unit};

/// Where a requisition is: draft → to approve → approved → ordered, or cancelled from draft, to
/// approve or approved. Ordered and cancelled are final (Sprint 17).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RequisitionState {
    Draft,
    /// Waiting for an approver: read-only.
    ToApprove,
    /// Lines are read-only, but someone with `requisitions:fulfill` may still change each line's
    /// supplier before Create purchase orders.
    Approved,
    /// Turned into purchase orders.
    Ordered,
    Cancelled,
}

impl RequisitionState {
    pub const ALL: [RequisitionState; 5] = [
        RequisitionState::Draft,
        RequisitionState::ToApprove,
        RequisitionState::Approved,
        RequisitionState::Ordered,
        RequisitionState::Cancelled,
    ];

    /// The stored and serialized value ("to_approve"), also the list's filter and Group by key.
    pub fn key(self) -> &'static str {
        match self {
            RequisitionState::Draft => "draft",
            RequisitionState::ToApprove => "to_approve",
            RequisitionState::Approved => "approved",
            RequisitionState::Ordered => "ordered",
            RequisitionState::Cancelled => "cancelled",
        }
    }

    pub fn from_key(key: &str) -> Option<RequisitionState> {
        RequisitionState::ALL.into_iter().find(|state| state.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            RequisitionState::Draft => "Draft",
            RequisitionState::ToApprove => "To approve",
            RequisitionState::Approved => "Approved",
            RequisitionState::Ordered => "Ordered",
            RequisitionState::Cancelled => "Cancelled",
        }
    }

    /// Ordered and cancelled requisitions never change again.
    pub fn is_final(self) -> bool {
        matches!(self, RequisitionState::Ordered | RequisitionState::Cancelled)
    }
}

/// A company's request for stock (Sprint 17): lines of products and quantities, approved like a
/// purchase order (`requisitions::*`, `approvals`), then turned into draft POs. Never deleted:
/// Cancel is final, so a number never disappears. Every write locks the requisition row first
/// (`lock_for_update`) and re-checks its state under the lock.
#[model]
pub struct Requisition {
    pub id: i64,
    pub company_id: i64,
    /// `REQ2600001`, from `numbering::next(&company, "REQ")` on create; unique in the company.
    pub number: String,
    #[default]
    pub state: RequisitionState,
    pub needed_by: Option<Date>,
    /// Why the stock is needed, up to [`Requisition::MAX_REASON`] characters.
    pub reason: Option<String>,
    pub created_by: Option<i64>,
    /// Everyone who changed the lines since the last approval, the creator first: with the
    /// creator and the requester, they count as "own" for approval. Approving empties it.
    #[default]
    pub editor_ids: Json<Vec<i64>>,
    /// The current approval request, open or decided.
    pub approval_id: Option<i64>,
    pub approved_at: Option<Timestamp>,
    pub ordered_by: Option<i64>,
    pub ordered_at: Option<Timestamp>,
    pub cancelled_by: Option<i64>,
    pub cancelled_at: Option<Timestamp>,
    pub cancel_reason: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
    #[has_many]
    pub lines: HasMany<RequisitionLine>,
}

impl Requisition {
    /// Its record type in the audit log, notes and notifications. Its entries (and its lines')
    /// are hidden without `requisitions:view`.
    pub const RECORD_TYPE: &'static str = "requisition";

    /// The document type `numbering::next` numbers it with.
    pub const NUMBER_CODE: &'static str = "REQ";

    /// The most lines a requisition may have.
    pub const MAX_LINES: usize = 200;

    /// The longest reason, in characters.
    pub const MAX_REASON: usize = 500;

    /// The noun of a taken number's error: "REQ2600004 was just taken by another requisition."
    pub const NOUN: &'static str = "requisition";
}

impl Audited for Requisition {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("state", "State"),
        ("needed_by", "Needed by"),
        // "Purpose", not "Reason": a refusal logs its own "Reason" change.
        ("reason", "Purpose"),
        ("cancel_reason", "Cancellation reason"),
    ];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new(
            Requisition::RECORD_TYPE,
            self.id,
            &self.number,
            Some(self.company_id),
        ))
    }

    /// A state change names the step: `requisition.cancelled`, `requisition.approval_requested`,
    /// `requisition.approved`, `requisition.ordered`. A return to draft (refused, withdrawn, reset)
    /// logs `updated`; the step that does it adds its own named change (`audit::change`), which
    /// this entry merges into.
    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        if event != ModelEvent::Updated || !changed.contains(&"state") {
            return None;
        }
        match self.state {
            RequisitionState::Cancelled => Some("requisition.cancelled"),
            RequisitionState::ToApprove => Some("requisition.approval_requested"),
            RequisitionState::Approved => Some("requisition.approved"),
            RequisitionState::Ordered => Some("requisition.ordered"),
            RequisitionState::Draft => None,
        }
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match column {
            "state" => Ok(format
                .readable(value)
                .map(|key| RequisitionState::from_key(&key).map_or(key, |state| state.label().to_owned()))),
            _ => Ok(format.readable(value)),
        }
    }
}

/// One line of a requisition: a product and a quantity in a unit of its category, with an
/// optional supplier and note. No prices: the PO line made from it takes them.
#[model]
pub struct RequisitionLine {
    pub id: i64,
    pub company_id: i64,
    pub requisition_id: i64,
    /// The order the lines show in, from 0.
    pub position: i32,
    pub product_id: i64,
    /// The product's, copied so the database holds `unit_id` to it.
    pub unit_category_id: i64,
    /// Above 0, 3 decimals, in `unit_id`.
    pub quantity: Decimal,
    /// Any unit of the product's unit category.
    pub unit_id: i64,
    /// A contact with the Supplier role; needed by Create purchase orders, not before. Left out of
    /// pages without `suppliers:view`.
    pub supplier_id: Option<i64>,
    /// Up to [`RequisitionLine::MAX_NOTE`] characters.
    pub note: Option<String>,
    /// The PO line Create purchase orders made from it; cleared if that line is deleted from its
    /// draft PO.
    pub purchase_order_line_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub requisition: BelongsTo<Requisition>,
    #[belongs_to]
    pub product: BelongsTo<Product>,
    #[belongs_to]
    pub unit: BelongsTo<Unit>,
    #[belongs_to(foreign_key = "supplier_id")]
    pub supplier: BelongsTo<Option<Partner>>,
    #[belongs_to]
    pub purchase_order_line: BelongsTo<Option<PurchaseOrderLine>>,
}

impl RequisitionLine {
    /// Its record type in the audit log, shown in its requisition's History.
    pub const RECORD_TYPE: &'static str = "requisition_line";

    /// The longest note, in characters.
    pub const MAX_NOTE: usize = 200;

    /// The supplier's label in History: the Audit log and the requisition page hide it without
    /// `suppliers:view`.
    pub const SUPPLIER: &'static str = "Supplier";
}

impl Audited for RequisitionLine {
    /// The unit shows with the quantity ("5 Box of 100"), so a unit change logs as a quantity one.
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("product_id", "Product"),
        ("quantity", "Quantity"),
        ("supplier_id", RequisitionLine::SUPPLIER),
        ("note", "Note"),
    ];

    const SHOWN_WITH: &'static [(&'static str, &'static str)] = &[("quantity", "unit_id")];

    fn shown_with(_column: &'static str, value: Value<'static>, with: &Value<'static>) -> Value<'static> {
        purchasing::quantity_joined_with_unit(value, with)
    }

    /// Named after its product ("Hex bolt M8"), in its requisition's History.
    async fn audit_record(&self) -> laravel::Result<Record> {
        let product = Product::query().filter(Product::id.eq(self.product_id)).first().await?;
        let label = product.map_or_else(|| format!("#{}", self.product_id), |product| product.name);
        Ok(
            Record::new(RequisitionLine::RECORD_TYPE, self.id, label, Some(self.company_id))
                .on(Requisition::RECORD_TYPE, self.requisition_id),
        )
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match column {
            "product_id" => purchasing::product_name(value, format).await,
            "supplier_id" => purchasing::partner_name(value, format).await,
            "quantity" => purchasing::quantity_with_unit(value, format).await,
            _ => Ok(format.readable(value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_requisition_state_key_is_its_serialized_value() {
        for state in RequisitionState::ALL {
            assert_eq!(serde_json::to_value(state).unwrap(), state.key());
            assert_eq!(RequisitionState::from_key(state.key()), Some(state));
        }
        assert_eq!(RequisitionState::from_key("Draft"), None);
    }

    #[test]
    fn only_ordered_and_cancelled_are_final() {
        let finals: Vec<RequisitionState> = RequisitionState::ALL
            .into_iter()
            .filter(|state| state.is_final())
            .collect();
        assert_eq!(finals, [RequisitionState::Ordered, RequisitionState::Cancelled]);
    }
}
