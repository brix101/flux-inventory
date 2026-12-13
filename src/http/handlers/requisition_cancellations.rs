//! Cancel a requisition (`requisitions:cancel`), with an optional reason, from draft, to approve or
//! approved. Final: a cancelled requisition never changes again, and it keeps its number (there is
//! no delete).

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::{ValidatesRequest, invalid};

use crate::access::Permission;
use crate::approvals;
use crate::audit::{self, Audited};
use crate::models::{Company, CompanyPolicy, Requisition, RequisitionState, User};
use crate::notes;

#[laravel::input]
pub struct CancellationForm {
    /// Up to 500 characters, like the purpose.
    #[validate(max_length(500))]
    reason: Option<String>,
}

/// Someone who may not cancel is refused before the form is read.
impl ValidatesRequest for CancellationForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        Ok(user
            .can(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
            .await?
            && user
                .can(CompanyPolicy::allows, (&company, &Permission::RequisitionsCancel))
                .await?)
    }
}

/// Cancels under the requisition's row lock. A waiting requisition's open request is withdrawn in
/// the same transaction and the approvers' request notifications are marked read, so the old
/// request can't approve it later. Ordered and cancelled ones are refused (field error `state`).
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    requisition: Requisition,
    Valid(form): Valid<CancellationForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsCancel))
        .await?;
    let reason = form
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|reason| !reason.is_empty());
    if let Some(refusal) = reason.and_then(notes::refused_character) {
        invalid!(reason => refusal);
    }
    let requisition_id = requisition.id;

    let requisition = audit::transaction(async || {
        let mut requisition = Requisition::query()
            .filter(Requisition::id.eq(requisition_id) & Requisition::company_id.eq(company.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let number = &requisition.number;
        match requisition.state {
            RequisitionState::Draft | RequisitionState::Approved => {}
            RequisitionState::ToApprove => {
                approvals::close_open_request(&requisition, &user).await?;
                audit::change(
                    requisition.audit_record().await?,
                    "requisition.cancelled",
                    "Approval request",
                    Some("Open".to_owned()),
                    Some("Withdrawn".to_owned()),
                )
                .await?;
            }
            RequisitionState::Ordered => {
                invalid!(state => format!("{number} is ordered, so it can't be cancelled."))
            }
            RequisitionState::Cancelled => invalid!(state => format!("{number} is already cancelled.")),
        }
        update!(requisition {
            state: RequisitionState::Cancelled,
            cancelled_by: Some(user.id),
            cancelled_at: Some(laravel::now().timestamp()),
            cancel_reason: reason,
        })
        .await?;
        Ok(requisition)
    })
    .await?;

    inertia::flash("toast", format!("Requisition {} cancelled.", requisition.number))?;

    Ok(Redirect::back())
}
