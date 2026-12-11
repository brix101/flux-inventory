//! A purchase order's approval, as a sub-resource of the PO: `store` approves a draft at once or
//! requests approval, `update` approves or refuses the open request, `destroy` withdraws it. The
//! rules (limits, own POs, fresh grants and the state re-checked under the PO's lock) are
//! `approvals`; these handlers pass it only the route's company and PO id, and what the user typed.
//!
//! Every input is the named form `approval`, so a refusal ("Add a line first.") never mixes with
//! the PO page's own form errors. Each also says what the page showed (the PO's version, or the
//! open request's id), so a step taken on a stale page is refused instead of acting on a PO the
//! user hasn't seen. The engine checks it under the PO's lock.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::ValidatesRequest;

use crate::access::Permission;
use crate::approvals::{self, Submitted};
use crate::models::{Company, CompanyPolicy, PurchaseOrder, User};

/// Approve at once, or Request approval with an optional note and approver. `version` is the
/// approval bar's (`approvals::Bar::version`). The note's length is checked again, trimmed, by the
/// engine (`approvals::MAX_NOTE_CHARS`, 500).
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

/// Someone who may not view this company's POs is refused before the form is read.
async fn may_view(request: &Request) -> laravel::Result<bool> {
    let Some(user) = request.user::<User>().await? else {
        return Ok(false);
    };
    let company: Company = request.model("company").await?;
    user.can(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await
}

impl ValidatesRequest for RequestForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        may_view(request).await
    }
}

/// Deciding needs approve on top of view, before the form is read.
impl ValidatesRequest for DecisionForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        if !may_view(request).await? {
            return Ok(false);
        }
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        user.can(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersApprove))
            .await
    }
}

impl ValidatesRequest for WithdrawalForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        may_view(request).await
    }
}

/// Approve (`purchase-orders:approve`, within the user's limit and not their own) or Request
/// approval (`purchase-orders:edit`) on a draft. 403 with neither permission.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    purchase_order: PurchaseOrder,
    Valid(form): Valid<RequestForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await?;
    let may_approve = user
        .can(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersApprove))
        .await?;
    let may_request = user
        .can(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersEdit))
        .await?;
    laravel::abort_unless(may_approve || may_request, 403)?;

    let request = approvals::Request {
        note: form.note,
        approver_id: form.approver_id,
        version: Some(form.version),
    };
    let submitted = approvals::submit::<PurchaseOrder>(&user, &company, purchase_order.id, request).await?;

    let number = &purchase_order.number;
    let toast = match submitted {
        Submitted::Approved => format!("Purchase order {number} approved."),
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

/// Approve or Refuse the open request (`purchase-orders:approve`; the engine checks the limit and
/// own POs against fresh grants under the PO's lock).
pub async fn update(
    user: Authenticated<User>,
    company: Company,
    purchase_order: PurchaseOrder,
    Valid(form): Valid<DecisionForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersApprove))
        .await?;

    let number = &purchase_order.number;
    let toast = if form.decision == "refuse" {
        let reason = form.decision_note.unwrap_or_default();
        approvals::refuse::<PurchaseOrder>(&user, &company, purchase_order.id, Some(form.approval_id), &reason).await?;
        format!("Purchase order {number} refused.")
    } else {
        approvals::approve::<PurchaseOrder>(&user, &company, purchase_order.id, Some(form.approval_id)).await?;
        format!("Purchase order {number} approved.")
    };
    inertia::flash("toast", toast)?;

    Ok(Redirect::back())
}

/// Withdraw the open request: the requester, or anyone with `purchase-orders:edit` (checked by
/// the engine under the PO's lock). The PO goes back to draft.
pub async fn destroy(
    user: Authenticated<User>,
    company: Company,
    purchase_order: PurchaseOrder,
    Valid(form): Valid<WithdrawalForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await?;

    approvals::withdraw::<PurchaseOrder>(&user, &company, purchase_order.id, Some(form.approval_id)).await?;
    inertia::flash(
        "toast",
        format!("Approval request for {} withdrawn.", purchase_order.number),
    )?;

    Ok(Redirect::back())
}

/// "Ana Reyes", "Ana Reyes and Ben Cruz", "Ana Reyes and 2 others".
fn people(names: &[String]) -> String {
    match names {
        [] => "nobody".to_owned(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [first, rest @ ..] => format!("{first} and {} others", rest.len()),
    }
}
