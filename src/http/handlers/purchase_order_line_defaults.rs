//! What a new PO line fills in for a supplier and product (JSON): the supplier price's unit, code
//! and, only in the company's currency, its price (`purchasing::line_defaults`).

use laravel::auth::Authenticated;
use laravel::prelude::*;
use serde::Serialize;

use crate::access::Permission;
use crate::models::{Company, CompanyPolicy, Partner, Product, User};
use crate::purchasing::{self, LineDefaults};

#[laravel::query]
pub struct LineDefaultsQuery {
    supplier_id: Option<i64>,
    product_id: Option<i64>,
}

/// The defaults with what the line needs of the product (`PoLineDefaults` in
/// `types/purchasing.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PoLineDefaults {
    #[serde(flatten)]
    defaults: LineDefaults,
    /// The line's description until edited.
    description: String,
    /// The unit picker offers this category's units.
    unit_category_id: i64,
}

/// For someone writing POs (`purchase-orders:create` or `:edit`). Supplier prices are supplier
/// data: without `suppliers:view` only the unit fills in (no code, price, minimum or lead time).
/// 404 for an unknown supplier or product. Never cached: prices and access change.
pub async fn show(
    user: Authenticated<User>,
    company: Company,
    Query(query): Query<LineDefaultsQuery>,
) -> laravel::Result<Response> {
    let can = async |permission: Permission| user.can(CompanyPolicy::allows, (&company, &permission)).await;
    let writes = can(Permission::PurchaseOrdersCreate).await? || can(Permission::PurchaseOrdersEdit).await?;
    laravel::abort_unless(writes, 403)?;
    let (Some(supplier_id), Some(product_id)) = (query.supplier_id, query.product_id) else {
        return Err(laravel::abort(404));
    };
    let supplier = Partner::find(supplier_id).await?.ok_or_else(|| laravel::abort(404))?;
    let product = Product::find(product_id).await?.ok_or_else(|| laravel::abort(404))?;

    let mut defaults = purchasing::line_defaults(&company, supplier.id, &product).await?;
    if !can(Permission::SuppliersView).await? {
        defaults = LineDefaults {
            unit_id: purchasing::purchase_unit(&company, &product).await?,
            supplier_code: None,
            unit_price: None,
            min_quantity: None,
            lead_time_days: None,
        };
    }

    Ok(Json(PoLineDefaults {
        defaults,
        description: product.name,
        unit_category_id: product.unit_category_id,
    })
    .with_header("cache-control", "private, no-store"))
}
