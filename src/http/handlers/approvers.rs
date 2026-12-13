use laravel::auth::Authenticated;
use laravel::prelude::*;
use serde::Serialize;

use crate::approvals::{self, Approvable};
use crate::models::{Company, CompanyPolicy, PurchaseOrder, Requisition, User};
use crate::records::RecordType;

#[laravel::query]
pub struct ApproversQuery {
    r#type: Option<String>,
    id: Option<i64>,
}

/// Someone the request dialog offers.
#[derive(Serialize)]
pub struct Approver {
    id: i64,
    name: String,
}

/// The members of this company who could decide the document if the signed-in user asked now
/// (`?type=purchase_order&id=12`, `?type=requisition&id=3`), by name: who Request approval may
/// pick. 404 for an unknown type or another company's document, 403 without the kind's view and
/// request permissions. Never cached: access and limits change.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(query): Query<ApproversQuery>,
) -> laravel::Result<Response> {
    let (Some(record_type), Some(id)) = (query.r#type, query.id) else {
        return Err(laravel::abort(404));
    };
    let approvers = match RecordType::from_key(&record_type) {
        Some(RecordType::PurchaseOrder) => approvers_of::<PurchaseOrder>(&user, &company, id).await?,
        Some(RecordType::Requisition) => approvers_of::<Requisition>(&user, &company, id).await?,
        _ => return Err(laravel::abort(404)),
    };
    Ok(Json(approvers).with_header("cache-control", "private, no-store"))
}

async fn approvers_of<D: Approvable>(user: &User, company: &Company, id: i64) -> laravel::Result<Vec<Approver>> {
    let rules = D::RULES;
    user.authorize(CompanyPolicy::allows, (company, &rules.view)).await?;
    user.authorize(CompanyPolicy::allows, (company, &rules.request)).await?;
    let document = D::find_in(company, id).await?;
    let amount = document.amount().await?;
    Ok(
        approvals::eligible_approvers(company, &document, &amount, Some(user.id))
            .await?
            .into_iter()
            .map(|approver| Approver {
                id: approver.id,
                name: approver.name,
            })
            .collect(),
    )
}
