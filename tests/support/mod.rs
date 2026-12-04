#![allow(dead_code)]

use app::models::{Company, CompanyUser, User};
use laravel::model::{create, joined};
use laravel::testing::prelude::*;

pub struct TwoCompanies {
    pub alpha: Company,
    pub beta: Company,
    pub alpha_user: User,
    pub beta_user: User,
}

/// Two companies with one member each, the base for every company-isolation test...
pub async fn two_companies() -> laravel::Result<TwoCompanies> {
    let alpha = create!(Company::factory() { name: "Alpha", code: "alpha" }).await?;
    let beta = create!(Company::factory() { name: "Beta", code: "beta" }).await?;
    let alpha_user = User::factory().create().await?;
    let beta_user = User::factory().create().await?;

    alpha
        .users()
        .attach((&alpha_user, joined!(CompanyUser { is_default: true })))
        .await?;
    beta.users()
        .attach((&beta_user, joined!(CompanyUser { is_default: true })))
        .await?;

    Ok(TwoCompanies {
        alpha,
        beta,
        alpha_user,
        beta_user,
    })
}

/// Fails unless `user` gets a 403 or 404 for `url`: another company's data must never load...
pub async fn assert_cannot_reach(app: &Application, user: &User, url: &str) {
    let response = app.get(url).acting_as(user).await;
    let status = response.status().as_u16();

    assert!(
        status == 403 || status == 404,
        "expected 403 or 404 for {url}, got {status}"
    );
}
