#![allow(dead_code)]

use app::access;
use app::models::{AuditLog, Company, CompanyUser, Group, GroupUser, Product, User};
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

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

/// A stocked product counted in pcs, owned by `owner`, with a fixed name and SKU so tests can
/// assert on them.
pub async fn product(owner: &Company, name: &str, sku: &str) -> laravel::Result<Product> {
    create!(Product::factory() { name: name, sku: sku, owner_company: owner }).await
}

/// A member of `company` who manages the catalog and product settings there and reads its Audit
/// log (Inventory Manager and Administrator).
pub async fn manager_of(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, &["inventory_manager", access::ADMINISTRATOR]).await?;
    Ok(user)
}

/// A third company, Gamma (code `gamma`), with its default groups and no members yet.
pub async fn gamma() -> laravel::Result<Company> {
    let gamma = create!(Company::factory() { name: "Gamma", code: "gamma" }).await?;
    access::create_default_groups(&gamma).await?;
    Ok(gamma)
}

/// Switches the company to another currency.
pub async fn use_currency(company: &Company, currency: &str) -> laravel::Result<()> {
    let mut company = company.clone();
    app::audit::transaction(async || {
        update!(company { currency: currency }).await?;
        Ok(())
    })
    .await
}

/// Every audit entry of a record, oldest first.
pub async fn entries(record_type: &str, record_id: i64) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::record_type.eq(record_type) & AuditLog::record_id.eq(record_id))
        .order_by(AuditLog::id)
        .get()
        .await
}

/// A record page's History as `user` sees it, loaded the way the page loads it (deferred).
pub async fn page_history(app: &Application, user: &User, url: String) -> Vec<Value> {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    let page = page.load_deferred_props().await;
    page.prop("history")
        .and_then(Value::as_array)
        .cloned()
        .expect("a history list")
}

/// The product form as the page fills it for `product`, with `changes` on top.
pub fn edit_form(product: &Product, changes: Value) -> Value {
    let mut form = json!({
        "name": product.name,
        "sku": product.sku,
        "barcode": product.barcode,
        "category_id": product.category_id,
        "product_type": product.product_type,
        "unit_category_id": product.unit_category_id,
        "stock_unit_id": product.stock_unit_id,
        "purchase_unit_id": product.purchase_unit_id,
        "description": product.description,
        "sale_price": product.sale_price.as_ref().map(|price| price.with_scale(4).to_string()),
    });
    for (key, value) in changes.as_object().expect("an object") {
        form[key] = value.clone();
    }
    form
}

/// Saves the product form with `changes` as `user` in the company with this code, and returns
/// the product as stored.
pub async fn save_product(
    app: &Application,
    user: &User,
    code: &str,
    product: &Product,
    changes: Value,
) -> laravel::Result<Product> {
    app.put(format!("/{code}/products/{}", product.id))
        .acting_as(user)
        .json(edit_form(product, changes))
        .await
        .assert_redirect();
    Product::find_or_fail(product.id).await
}

/// Sets the company's own sale price for the product (`null` clears it), as `user`.
pub async fn set_price_here(app: &Application, user: &User, code: &str, product: &Product, price: Value) {
    app.put(format!("/{code}/products/{}/settings", product.id))
        .acting_as(user)
        .json(json!({ "average_cost": null, "sale_price": price, "reorder_level": null, "purchase_unit_id": null }))
        .await
        .assert_redirect();
}
