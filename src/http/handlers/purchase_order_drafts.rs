//! Back to draft (`purchase-orders:edit`): an approved PO with nothing received goes back to
//! draft, so its supplier and lines can change, and it needs approving again. Its approval stays in
//! the database and the History, but the PO no longer points at it, so the page shows no
//! "Approved by" on the draft. From Sprint 18, a PO with a payment not voided is refused too.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::update;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::access::Permission;
use crate::audit::{self, Audited};
use crate::models::{Company, CompanyPolicy, PoState, PurchaseOrder, PurchaseOrderLine, User};

/// Under the PO's row lock: only an approved PO with nothing received; anything else is a field
/// error `state`, shown above the PO's card.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    purchase_order: PurchaseOrder,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersEdit))
        .await?;
    let order_id = purchase_order.id;

    let order = audit::transaction(async || {
        let mut order = PurchaseOrder::query()
            .filter(PurchaseOrder::id.eq(order_id) & PurchaseOrder::company_id.eq(company.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let number = order.number.clone();
        match order.state {
            PoState::Approved => {}
            PoState::Draft => invalid!(state => format!("{number} is already a draft.")),
            PoState::ToApprove => {
                invalid!(state => format!("{number} is waiting for approval. Withdraw the request instead."))
            }
            PoState::PartiallyReceived | PoState::Received => {
                invalid!(state => format!("{number} has received stock, so it can't go back to draft."))
            }
            PoState::Cancelled => invalid!(state => format!("{number} is cancelled.")),
        }
        let received = PurchaseOrderLine::query()
            .filter(
                PurchaseOrderLine::purchase_order_id.eq(order.id)
                    & PurchaseOrderLine::company_id.eq(company.id)
                    & PurchaseOrderLine::received_quantity.gt(Decimal::default()),
            )
            .exists()
            .await?;
        if received {
            invalid!(state => format!("{number} has received stock, so it can't go back to draft."));
        }

        update!(order {
            state: PoState::Draft,
            approved_at: None,
            approval_id: None,
        })
        .await?;
        audit::change(
            order.audit_record().await?,
            "po.reset_to_draft",
            "Approval",
            Some("Approved".to_owned()),
            Some("Needed again".to_owned()),
        )
        .await?;
        Ok(order)
    })
    .await?;

    inertia::flash("toast", format!("Purchase order {} set back to draft.", order.number))?;

    Ok(Redirect::back())
}
