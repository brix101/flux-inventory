//! Back to draft (`requisitions:edit`): an approved requisition goes back to draft, so its lines
//! can change, and it needs approving again. Its approval stays in the database and the History,
//! but the requisition no longer points at it. A waiting one is withdrawn instead; an ordered or
//! cancelled one is final.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::access::Permission;
use crate::audit::{self, Audited};
use crate::models::{Company, CompanyPolicy, Requisition, RequisitionState, User};

/// Under the requisition's row lock: only an approved requisition; anything else is a field error
/// `state`, shown above the requisition's card.
pub async fn store(user: Authenticated<User>, company: Company, requisition: Requisition) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsEdit))
        .await?;
    let requisition_id = requisition.id;

    let requisition = audit::transaction(async || {
        let mut requisition = Requisition::query()
            .filter(Requisition::id.eq(requisition_id) & Requisition::company_id.eq(company.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let number = requisition.number.clone();
        match requisition.state {
            RequisitionState::Approved => {}
            RequisitionState::Draft => invalid!(state => format!("{number} is already a draft.")),
            RequisitionState::ToApprove => {
                invalid!(state => format!("{number} is waiting for approval. Withdraw the request instead."))
            }
            RequisitionState::Ordered => {
                invalid!(state => format!("{number} is ordered, so it can't go back to draft."))
            }
            RequisitionState::Cancelled => invalid!(state => format!("{number} is cancelled.")),
        }

        update!(requisition {
            state: RequisitionState::Draft,
            approved_at: None,
            approval_id: None,
        })
        .await?;
        audit::change(
            requisition.audit_record().await?,
            "requisition.reset_to_draft",
            "Approval",
            Some("Approved".to_owned()),
            Some("Needed again".to_owned()),
        )
        .await?;
        Ok(requisition)
    })
    .await?;

    inertia::flash(
        "toast",
        format!("Requisition {} set back to draft.", requisition.number),
    )?;

    Ok(Redirect::back())
}
