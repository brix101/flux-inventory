//! Cancel a purchase order (`purchase-orders:cancel`), with an optional reason. Final: a cancelled
//! PO never changes again, and it keeps its number (there is no delete).

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::{ValidatesRequest, invalid};

use crate::access::Permission;
use crate::approvals;
use crate::audit::{self, Audited};
use crate::models::{Company, CompanyPolicy, PoState, PurchaseOrder, PurchaseOrderLine, User};
use crate::notes;

#[laravel::input]
pub struct CancellationForm {
    #[validate(max_length(1000))]
    reason: Option<String>,
}

/// Someone who may not cancel is refused before the form is read.
impl ValidatesRequest for CancellationForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        user.can(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersCancel))
            .await
    }
}

/// Cancels a draft, a PO waiting for approval or an approved one while nothing is received, under
/// the PO's row lock. A waiting PO's open request is withdrawn in the same transaction, and the
/// approvers' request notifications are marked read, so the old request can't approve it later.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    purchase_order: PurchaseOrder,
    Valid(form): Valid<CancellationForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersCancel))
        .await?;
    let reason = form
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|reason| !reason.is_empty());
    if let Some(refusal) = reason.and_then(notes::refused_character) {
        invalid!(reason => refusal);
    }
    let order_id = purchase_order.id;

    let order = audit::transaction(async || {
        let mut order = PurchaseOrder::query()
            .filter(PurchaseOrder::id.eq(order_id) & PurchaseOrder::company_id.eq(company.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let number = &order.number;
        match order.state {
            PoState::Draft => {}
            PoState::Approved => {
                let received = PurchaseOrderLine::query()
                    .filter(
                        PurchaseOrderLine::purchase_order_id.eq(order.id)
                            & PurchaseOrderLine::received_quantity.gt(laravel::numeric::Decimal::default()),
                    )
                    .exists()
                    .await?;
                if received {
                    invalid!(state => format!("{number} has received stock, so it can't be cancelled."));
                }
            }
            PoState::ToApprove => {
                approvals::close_open_request(&order, &user).await?;
                audit::change(
                    order.audit_record().await?,
                    "po.cancelled",
                    "Approval request",
                    Some("Open".to_owned()),
                    Some("Withdrawn".to_owned()),
                )
                .await?;
            }
            PoState::PartiallyReceived | PoState::Received => {
                invalid!(state => format!("{number} has received stock, so it can't be cancelled."))
            }
            PoState::Cancelled => invalid!(state => format!("{number} is already cancelled.")),
        }
        update!(order {
            state: PoState::Cancelled,
            cancelled_by: Some(user.id),
            cancelled_at: Some(laravel::now().timestamp()),
            cancel_reason: reason,
        })
        .await?;
        Ok(order)
    })
    .await?;

    inertia::flash("toast", format!("Purchase order {} cancelled.", order.number))?;

    Ok(Redirect::back())
}
