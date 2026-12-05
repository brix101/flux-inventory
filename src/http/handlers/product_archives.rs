//! Archiving a product hides it in every company. It still opens and keeps its history.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::access::Permission;
use crate::audit;
use crate::models::{Company, CompanyPolicy, Product, User};

pub async fn store(user: Authenticated<User>, company: Company, product: Product) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CatalogEdit))
        .await?;

    let name = product.name.clone();
    set_active(product, false).await?;
    inertia::flash("toast", format!("{name} archived in every company."))?;

    Ok(Redirect::back())
}

pub async fn destroy(user: Authenticated<User>, company: Company, product: Product) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CatalogEdit))
        .await?;

    let name = product.name.clone();
    set_active(product, true).await?;
    inertia::flash("toast", format!("{name} restored."))?;

    Ok(Redirect::back())
}

async fn set_active(product: Product, active: bool) -> laravel::Result<()> {
    audit::transaction(async || {
        let mut product = product;
        update!(product { active: active }).await?;
        Ok(())
    })
    .await
}
