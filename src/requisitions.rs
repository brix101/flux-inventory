//! Requisitions (Sprint 17): a company's request for stock, approved through [`approvals`] like a
//! purchase order but without an amount or a limit, then turned into draft POs.
//!
//! Who may approve: `requisitions:approve`, and not their own (they created it, asked for its
//! approval, or changed its lines since its last approval) unless they hold
//! `requisitions:approve-own`. Refusing needs `requisitions:reject` instead of approve, with the
//! same "own" rule. Approvals never give an "over limit" reason for a requisition ([`Limit::None`]),
//! and never show an amount (`shows_amount: false`).
//!
//! Create purchase orders (slice A5) will be
//! `pub async fn order(user: &User, company: &Company, id: i64) -> laravel::Result<Vec<PurchaseOrder>>`,
//! inside one `audit::transaction`:
//! - lock the requisition (`FOR UPDATE`), re-check it is approved and that the user still holds
//!   `requisitions:fulfill` and `purchase-orders:create` (fresh grants), then lock the lines'
//!   suppliers `FOR SHARE` in id order; every line needs an active supplier not hidden here (the
//!   error names the line);
//! - make one draft PO per supplier, in the order of each supplier's first line, with
//!   `requisition_id` set, its expected date the needed-by date else `purchasing::expected_date`,
//!   and only PO numbers (`numbering::next(&company, "PO")`; the REQ number was taken on create);
//! - build every PO line only through `purchasing::line_defaults` and the shared PO line writer
//!   (today `purchase_orders::write_lines`), never by hand: they keep the requisition line's unit
//!   and quantity, take the supplier's code and, only in this company's currency, the supplier
//!   price converted to the line's unit (half up, 4 decimals), else 0. Taxes (slice C4) are added
//!   in `line_defaults` and the writer, so POs made here get them without another change;
//! - link each requisition line to its PO line (`purchase_order_line_id`), set the requisition to
//!   ordered (`ordered_by`, `ordered_at`; the `requisition.ordered` entry names the PO numbers).

use laravel::db::{self, Json};
use laravel::model::update;
use laravel::numeric::Decimal;

use crate::access::Permission;
use crate::approvals::{Approvable, Events, Limit, Rules, Stage};
use crate::models::{Approval, Company, Requisition, RequisitionLine, RequisitionState};
use crate::records::{RecordType, Target};

impl Approvable for Requisition {
    const RULES: Rules = Rules {
        record_type: RecordType::Requisition,
        noun: Requisition::NOUN,
        plural: "requisitions",
        view: Permission::RequisitionsView,
        approve: Permission::RequisitionsApprove,
        approve_own: Permission::RequisitionsApproveOwn,
        request: Permission::RequisitionsEdit,
        refuse: Some(Permission::RequisitionsReject),
        limit: Limit::None,
        shows_amount: false,
        events: Events {
            requested: "requisition.approval_requested",
            approved: "requisition.approved",
            refused: "requisition.refused",
            withdrawn: "requisition.approval_withdrawn",
        },
    };

    async fn locked(company: &Company, id: i64) -> laravel::Result<Self> {
        Requisition::query()
            .filter(Requisition::id.eq(id) & Requisition::company_id.eq(company.id))
            .lock_for_update()
            .first()
            .await?
            .ok_or_else(|| laravel::abort(404))
    }

    async fn find_in(company: &Company, id: i64) -> laravel::Result<Self> {
        Requisition::query()
            .filter(Requisition::id.eq(id) & Requisition::company_id.eq(company.id))
            .first()
            .await?
            .ok_or_else(|| laravel::abort(404))
    }

    fn document_id(&self) -> i64 {
        self.id
    }

    fn company_id(&self) -> i64 {
        self.company_id
    }

    fn number(&self) -> &str {
        &self.number
    }

    fn creator_id(&self) -> Option<i64> {
        self.created_by
    }

    fn editor_ids(&self) -> &[i64] {
        &self.editor_ids.0
    }

    /// Every save writes `updated_at`; a line save touches the requisition too (slice A2).
    fn version(&self) -> String {
        self.updated_at.to_string()
    }

    fn approval_id(&self) -> Option<i64> {
        self.approval_id
    }

    fn stage(&self) -> Stage {
        match self.state {
            RequisitionState::Draft => Stage::Draft,
            RequisitionState::ToApprove => Stage::Waiting,
            RequisitionState::Approved => Stage::Approved,
            RequisitionState::Ordered | RequisitionState::Cancelled => Stage::Closed,
        }
    }

    /// No amount: requisitions have no prices, and approving one has no limit.
    async fn amount(&self) -> laravel::Result<Decimal> {
        Ok(Decimal::default())
    }

    async fn not_ready(&self) -> laravel::Result<Option<&'static str>> {
        let has_lines = RequisitionLine::query()
            .filter(RequisitionLine::requisition_id.eq(self.id) & RequisitionLine::company_id.eq(self.company_id))
            .exists()
            .await?;
        Ok((!has_lines).then_some("Add a line first."))
    }

    async fn mark_waiting(&mut self, approval: &Approval) -> laravel::Result<()> {
        update!(self {
            state: RequisitionState::ToApprove,
            approval_id: Some(approval.id),
        })
        .await
    }

    async fn mark_approved(&mut self, approval: &Approval) -> laravel::Result<()> {
        update!(self {
            state: RequisitionState::Approved,
            approval_id: Some(approval.id),
            approved_at: Some(laravel::now().timestamp()),
            editor_ids: Json(Vec::new()),
        })
        .await
    }

    async fn mark_draft(&mut self) -> laravel::Result<()> {
        update!(self {
            state: RequisitionState::Draft,
            approved_at: None,
        })
        .await
    }

    fn waiting_on(approval_ids: Vec<i64>, not_own_to: Option<i64>) -> db::Condition {
        let waiting = Requisition::state.eq(RequisitionState::ToApprove) & Requisition::approval_id.is_in(approval_ids);
        match not_own_to {
            Some(user_id) => {
                waiting
                    & (Requisition::created_by.is_null() | Requisition::created_by.ne(user_id))
                    & !Requisition::editor_ids.json_contains(user_id)
            }
            None => waiting,
        }
    }

    fn target(&self) -> Target {
        Target::Requisition(self.clone())
    }
}

/// The ids of the companies, other than `except`, with a requisition line for the product: they
/// use it (the "also uses" confirm), as a PO line does.
pub async fn companies_requesting_product(product_id: i64, except: i64) -> laravel::Result<Vec<i64>> {
    db::query!(
        "SELECT DISTINCT company_id FROM requisition_lines \
         WHERE product_id = {product_id} AND company_id <> {except}"
    )
    .select_as::<i64>()
    .await
}

/// The ids of the companies, other than `except`, with a requisition line naming the supplier:
/// they use the contact (the "also uses" confirm), as a PO does.
pub async fn companies_requesting_from(supplier_id: i64, except: i64) -> laravel::Result<Vec<i64>> {
    db::query!(
        "SELECT DISTINCT company_id FROM requisition_lines \
         WHERE supplier_id = {supplier_id} AND company_id <> {except}"
    )
    .select_as::<i64>()
    .await
}
