use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};

use crate::access::Permission;
use crate::audit;
use crate::http::handlers::products::has_moves_here;
use crate::models::{Company, CompanyPolicy, CompanyProduct, Product, ProductType, Unit, UnitCategory, User};

/// This company's settings for a product. Its own form name keeps its errors apart from the
/// product form's on the same page (both have a purchase unit).
#[laravel::input]
#[validate(authenticated, form = "settings")]
pub struct SettingsForm {
    #[validate(decimal(0, 4), min_value(0), max_value(9999999999), label = "average cost")]
    average_cost: Option<Decimal>,
    /// The average cost the page loaded. A posted cost equal to it was left alone, so the stored
    /// cost stays: a receipt may have changed it since the page opened.
    average_cost_loaded: Sometimes<Option<Decimal>>,
    #[validate(decimal(0, 4), min_value(0), max_value(9999999999), label = "sale price")]
    sale_price: Option<Decimal>,
    #[validate(decimal(0, 3), min_value(0), max_value(99999999999), label = "reorder level")]
    reorder_level: Option<Decimal>,
    #[validate(exists(Unit::id), label = "purchase unit")]
    purchase_unit_id: Option<i64>,
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    product: Product,
    Valid(form): Valid<SettingsForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsEdit))
        .await?;
    if let Some(unit_id) = form.purchase_unit_id {
        let unit = Unit::find_or_fail(unit_id).await?;
        if unit.unit_category_id != product.unit_category_id {
            let category = UnitCategory::find_or_fail(product.unit_category_id).await?;
            invalid!(purchase_unit_id => format!("Pick a unit of {}.", category.name.to_lowercase()));
        }
    }
    let loaded_cost = form.average_cost_loaded.present().cloned().flatten();

    audit::transaction(async || {
        // Two first saves at once would both create the row: the second waits here and finds it.
        // The stock engine holds the product row too, so no move lands while this save checks.
        let existing = CompanyProduct::locked_for(company.id, product.id).await?;
        // Read again under the lock: the type may have changed since the request loaded it.
        let is_service = Product::find_or_fail(product.id).await?.product_type == ProductType::Service;
        let stored_cost = existing
            .as_ref()
            .map(|row| row.average_cost.clone())
            .unwrap_or_default();
        let stored_level = existing.as_ref().and_then(|row| row.reorder_level.clone());

        // A cost left as the page loaded it, or left out while moves set it, keeps the stored one:
        // a receipt may have changed it since. Once the company has moved the product, typing
        // another is refused.
        let left_alone = |cost: &Decimal| loaded_cost.as_ref().is_some_and(|loaded| same(cost, loaded));
        let average_cost = match &form.average_cost {
            Some(cost) if left_alone(cost) || same(cost, &stored_cost) => stored_cost,
            cost if has_moves_here(company.id, product.id).await? => {
                if cost.is_some() {
                    invalid!(average_cost => "Stock moves set the average cost: receive or adjust stock instead.");
                }
                stored_cost
            }
            cost => cost.clone().unwrap_or_default(),
        };
        // A Service keeps the reorder level it had as Stocked (the form hides it); it gets no new one.
        let reorder_level = if is_service {
            match &form.reorder_level {
                Some(level) if stored_level.as_ref().is_none_or(|stored| !same(level, stored)) => {
                    invalid!(reorder_level => "A service has no stock, so it has no reorder level.")
                }
                _ => stored_level,
            }
        } else {
            form.reorder_level.clone()
        };

        match existing {
            Some(mut row) => {
                update!(row {
                    average_cost: average_cost,
                    sale_price: form.sale_price.clone(),
                    reorder_level: reorder_level,
                    purchase_unit_id: form.purchase_unit_id,
                })
                .await?;
            }
            // The row is created the first time the company changes a setting.
            None if average_cost.is_zero()
                && form.sale_price.is_none()
                && reorder_level.is_none()
                && form.purchase_unit_id.is_none() => {}
            None => {
                create!(CompanyProduct {
                    company_id: company.id,
                    product_id: product.id,
                    unit_category_id: product.unit_category_id,
                    average_cost: average_cost,
                    sale_price: form.sale_price.clone(),
                    reorder_level: reorder_level,
                    purchase_unit_id: form.purchase_unit_id,
                })
                .await?;
            }
        }
        Ok(())
    })
    .await?;

    inertia::flash(
        "toast",
        format!("{} settings for {} saved.", company.name, product.name),
    )?;

    Ok(Redirect::back())
}

/// Decimals are the same when their amounts are, whatever their scale ("10.5" and "10.5000").
fn same(a: &Decimal, b: &Decimal) -> bool {
    a.normalized() == b.normalized()
}
