use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::access::Permission;
use crate::audit;
use crate::models::{Company, CompanyPolicy, CompanyProduct, Product, ProductType, Unit, UnitCategory, User};

/// This company's settings for a product. Its own form name keeps its errors apart from the
/// product form's on the same page (both have a purchase unit).
#[laravel::input]
#[validate(authenticated, form = "settings")]
pub struct SettingsForm {
    #[validate(decimal(0, 4), min_value(0), max_value(9999999999), label = "average cost")]
    average_cost: Option<Decimal>,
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
    if product.product_type == ProductType::Service && form.reorder_level.is_some() {
        invalid!(reorder_level => "A service has no stock, so it has no reorder level.");
    }
    if let Some(unit_id) = form.purchase_unit_id {
        let unit = Unit::find_or_fail(unit_id).await?;
        if unit.unit_category_id != product.unit_category_id {
            let category = UnitCategory::find_or_fail(product.unit_category_id).await?;
            invalid!(purchase_unit_id => format!("Pick a unit of {}.", category.name.to_lowercase()));
        }
    }

    let average_cost = form.average_cost.clone().unwrap_or_default();
    let all_defaults = average_cost.is_zero()
        && form.sale_price.is_none()
        && form.reorder_level.is_none()
        && form.purchase_unit_id.is_none();

    audit::transaction(async || {
        // Two first saves at once would both create the row: the second waits here and finds it.
        let existing = CompanyProduct::locked_for(company.id, product.id).await?;
        match existing {
            Some(mut row) => {
                update!(row {
                    average_cost: average_cost,
                    sale_price: form.sale_price,
                    reorder_level: form.reorder_level,
                    purchase_unit_id: form.purchase_unit_id,
                })
                .await?;
            }
            // The row is created the first time the company changes a setting.
            None if all_defaults => {}
            None => {
                create!(CompanyProduct {
                    company_id: company.id,
                    product_id: product.id,
                    unit_category_id: product.unit_category_id,
                    average_cost: average_cost,
                    sale_price: form.sale_price,
                    reorder_level: form.reorder_level,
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
