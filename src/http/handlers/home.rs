use laravel::auth::Authenticated;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::http::handlers::dashboard;
use crate::models::{Company, CompanyUser, User};

#[laravel::auth::page(home)]
pub async fn show(user: Authenticated<User>) -> laravel::Result<Response> {
    let company = user
        .companies()
        .query()
        .filter(Company::is_active.eq(true))
        .order_by(CompanyUser::is_default.desc())
        .order_by(Company::name)
        .first()
        .await?;

    Ok(match company {
        Some(company) => redirect!(dashboard::show, &company).into_response(),
        None => inertia::render("NoCompany", props! {}).into_response(),
    })
}
