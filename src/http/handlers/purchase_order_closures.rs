//! No backorder (`purchase-orders:edit`, Sprint 15): closes a partially received PO with what it
//! received so far, through `receiving::close_backorder`, so Forecast drops what's left. An approved
//! PO with nothing received is refused (it is cancelled instead), as is any other state; the
//! refusals are field errors on `state`.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;

use crate::access::Permission;
use crate::models::{Company, CompanyPolicy, PurchaseOrder, User};
use crate::receiving;

/// The PO comes through the company's scoped binding; the engine locks it again by company.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    purchase_order: PurchaseOrder,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersEdit))
        .await?;

    Box::pin(receiving::close_backorder(&company, purchase_order.id)).await?;

    inertia::flash(
        "toast",
        format!("Purchase order {} received, with no backorder.", purchase_order.number),
    )?;

    Ok(Redirect::back())
}
