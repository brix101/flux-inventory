//! Hiding a product in one company: it leaves that company's lists only. It still opens there
//! and keeps its history; other companies are not affected.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;

use crate::access::Permission;
use crate::audit;
use crate::models::{Company, CompanyPolicy, CompanyProduct, Product, User};

pub async fn store(user: Authenticated<User>, company: Company, product: Product) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsDelete))
        .await?;

    set_active(&company, &product, false).await?;
    inertia::flash("toast", format!("{} hidden in {}.", product.name, company.name))?;

    Ok(Redirect::back())
}

pub async fn destroy(user: Authenticated<User>, company: Company, product: Product) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsDelete))
        .await?;

    set_active(&company, &product, true).await?;
    inertia::flash("toast", format!("{} shown in {} again.", product.name, company.name))?;

    Ok(Redirect::back())
}

/// Without a settings row the product is shown, so showing it needs no row.
async fn set_active(company: &Company, product: &Product, active: bool) -> laravel::Result<()> {
    audit::transaction(async || {
        match CompanyProduct::locked_for(company.id, product.id).await? {
            Some(mut row) => {
                update!(row { active: active }).await?;
            }
            None if !active => {
                create!(CompanyProduct {
                    company_id: company.id,
                    product_id: product.id,
                    unit_category_id: product.unit_category_id,
                    active: false,
                })
                .await?;
            }
            None => {}
        }
        Ok(())
    })
    .await
}
