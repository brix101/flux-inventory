#![allow(dead_code)]

use app::access;
use app::models::{Company, CompanyUser, Group, GroupUser, User};
use laravel::model::{create, joined};
use laravel::testing::prelude::*;

pub struct TwoCompanies {
    pub alpha: Company,
    pub beta: Company,
    pub alpha_user: User,
    pub beta_user: User,
}

/// Two companies with one member each, the base for every company-isolation test...
///
/// The members get fixed names: the factory's random ones (Aaron, Zelda, Dana, Reyes, ...) would
/// sort before "Ada Admin", after "Zed Zamora" or match a test's search on some runs.
pub async fn two_companies() -> laravel::Result<TwoCompanies> {
    let alpha = create!(Company::factory() { name: "Alpha", code: "alpha" }).await?;
    let beta = create!(Company::factory() { name: "Beta", code: "beta" }).await?;
    let alpha_user = create!(User::factory() { name: "Mia Member", email: "mia@member.test" }).await?;
    let beta_user = create!(User::factory() { name: "Bea Member", email: "bea@member.test" }).await?;

    alpha
        .users()
        .attach((&alpha_user, joined!(CompanyUser { is_default: true })))
        .await?;
    beta.users()
        .attach((&beta_user, joined!(CompanyUser { is_default: true })))
        .await?;
    access::create_default_groups(&alpha).await?;
    access::create_default_groups(&beta).await?;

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

/// The company's default group with this key, such as `sales_manager`.
pub async fn group(company: &Company, key: &str) -> laravel::Result<Group> {
    Group::query()
        .filter(Group::company_id.eq(company.id) & Group::key.eq(key))
        .first_or_fail()
        .await
}

/// Adds `user` to the company's default groups with these keys.
pub async fn put_in_groups(company: &Company, user: &User, keys: &[&str]) -> laravel::Result<()> {
    for key in keys {
        group(company, key)
            .await?
            .users()
            .attach((user, joined!(GroupUser { company_id: company.id })))
            .await?;
    }
    Ok(())
}

/// Makes `user` a member of `company` (not their default) with no groups yet.
pub async fn join(company: &Company, user: &User) -> laravel::Result<()> {
    company
        .users()
        .attach((user, joined!(CompanyUser { is_default: false })))
        .await
}
