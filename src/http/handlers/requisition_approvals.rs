//! A requisition's approval, as a sub-resource of the requisition. The rules (own requisitions,
//! `requisitions:reject` for refusing, fresh grants and the state re-checked under the
//! requisition's lock) are `approvals`; these handlers pass it only the route's company and
//! requisition id, and what the user typed. No amount and no limit.
//!
//! Every input is the named form `approval`, as on the PO side, so a refusal ("Add a line first.")
//! never mixes with the requisition page's own form errors, and each says what the page showed
//! (the requisition's version, or the open request's id) so a step on a stale page is refused.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::ValidatesRequest;

use crate::access::Permission;
use crate::approvals::{self, Submitted, people};
use crate::models::{Company, CompanyPolicy, Requisition, User};

/// Approve at once, or Request approval with an optional note and approver. `version` is the
/// approval bar's (`approvals::Bar::version`). The note is checked again, trimmed, by the engine.
#[laravel::input]
#[validate(form = "approval")]
pub struct RequestForm {
    #[validate(max_length(500))]
    note: Option<String>,
    approver_id: Option<i64>,
    #[validate(required, max_length(64))]
    version: String,
}

/// Approve or Refuse the open request; a refusal needs its reason (`decision_note`).
/// `approval_id` is the open request the page showed.
#[laravel::input]
#[validate(form = "approval")]
pub struct DecisionForm {
    #[validate(required, one_of("approve", "refuse"))]
    decision: String,
    #[validate(max_length(500))]
    decision_note: Option<String>,
    #[validate(required)]
    approval_id: i64,
}

/// Withdraw sends the open request the page showed.
#[laravel::input]
#[validate(form = "approval")]
pub struct WithdrawalForm {
    #[validate(required)]
    approval_id: i64,
}

/// Whether the signed-in user holds, in the route's company, one permission of each of `needs`
/// (cached grants, the user and company loaded once: an early 403 before the form is read; the
/// engine checks again, fresh, under the lock).
async fn may(request: &Request, needs: &[&[Permission]]) -> laravel::Result<bool> {
    let Some(user) = request.user::<User>().await? else {
        return Ok(false);
    };
    let company: Company = request.model("company").await?;
    for any_of in needs {
        let mut held = false;
        for permission in *any_of {
            if user.can(CompanyPolicy::allows, (&company, permission)).await? {
                held = true;
                break;
            }
        }
        if !held {
            return Ok(false);
        }
    }
    Ok(true)
}

impl ValidatesRequest for RequestForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        may(request, &[&[Permission::RequisitionsView]]).await
    }
}

/// Deciding needs approve or reject on top of view, before the form is read.
impl ValidatesRequest for DecisionForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        may(
            request,
            &[
                &[Permission::RequisitionsView],
                &[Permission::RequisitionsApprove, Permission::RequisitionsReject],
            ],
        )
        .await
    }
}

impl ValidatesRequest for WithdrawalForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        may(request, &[&[Permission::RequisitionsView]]).await
    }
}

/// Approve (`requisitions:approve`, not their own without `requisitions:approve-own`) or Request
/// approval (`requisitions:edit`) on a draft. 403 with neither permission.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    requisition: Requisition,
    Valid(form): Valid<RequestForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;
    let may_approve = user
        .can(CompanyPolicy::allows, (&company, &Permission::RequisitionsApprove))
        .await?;
    let may_request = user
        .can(CompanyPolicy::allows, (&company, &Permission::RequisitionsEdit))
        .await?;
    laravel::abort_unless(may_approve || may_request, 403)?;

    let request = approvals::Request {
        note: form.note,
        approver_id: form.approver_id,
        version: Some(form.version),
    };
    let submitted = approvals::submit::<Requisition>(&user, &company, requisition.id, request).await?;

    let number = &requisition.number;
    let toast = match submitted {
        Submitted::Approved => format!("Requisition {number} approved."),
        Submitted::Requested {
            nobody: Some(nobody), ..
        } => format!("Approval requested for {number}. {nobody}"),
        Submitted::Requested { notified, .. } => {
            format!("Approval requested for {number} from {}.", people(&notified))
        }
    };
    inertia::flash("toast", toast)?;

    Ok(Redirect::back())
}

/// Approve (`requisitions:approve`) or Refuse (`requisitions:reject`, with a reason) the open
/// request; the engine checks both, and the own rule, against fresh grants under the lock.
pub async fn update(
    user: Authenticated<User>,
    company: Company,
    requisition: Requisition,
    Valid(form): Valid<DecisionForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;

    let number = &requisition.number;
    let toast = if form.decision == "refuse" {
        user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsReject))
            .await?;
        let reason = form.decision_note.unwrap_or_default();
        approvals::refuse::<Requisition>(&user, &company, requisition.id, Some(form.approval_id), &reason).await?;
        format!("Requisition {number} refused.")
    } else {
        user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsApprove))
            .await?;
        approvals::approve::<Requisition>(&user, &company, requisition.id, Some(form.approval_id)).await?;
        format!("Requisition {number} approved.")
    };
    inertia::flash("toast", toast)?;

    Ok(Redirect::back())
}

/// Withdraw the open request: the requester, or anyone with `requisitions:edit` (checked by the
/// engine under the lock). The requisition goes back to draft.
pub async fn destroy(
    user: Authenticated<User>,
    company: Company,
    requisition: Requisition,
    Valid(form): Valid<WithdrawalForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;

    approvals::withdraw::<Requisition>(&user, &company, requisition.id, Some(form.approval_id)).await?;
    inertia::flash(
        "toast",
        format!("Approval request for {} withdrawn.", requisition.number),
    )?;

    Ok(Redirect::back())
}
