//! Every catalog route for each default group, plus super admins: what a group can't do is
//! refused by the server (403), not only hidden in React.

mod support;

use app::models::{Category, Company, CompanyProduct, Product, Unit, UnitCategory, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use support::{TwoCompanies, join, product, put_in_groups, two_companies};

const GROUPS: &[&str] = &[
    "viewer",
    "inventory_user",
    "inventory_manager",
    "purchase_user",
    "purchase_manager",
    "sales_own",
    "sales_all",
    "sales_manager",
    "settings_admin",
];

/// The default groups holding each permission the catalog checks (including implied groups).
fn holds(group: &str, permission: &str) -> bool {
    match permission {
        "products:view" => group != "settings_admin",
        "categories:view" => matches!(group, "viewer" | "inventory_user" | "inventory_manager"),
        // products:create, products:edit, products:delete, catalog:edit, categories:create/edit/delete.
        _ => group == "inventory_manager",
    }
}

struct Fixture {
    product: Product,
    category: Category,
    spare_category: Category,
    unit: Unit,
    spare_unit: Unit,
}

async fn fixture(owner: &Company) -> laravel::Result<Fixture> {
    Ok(Fixture {
        product: product(owner, "Hex bolt M8", "HB-M8").await?,
        category: create!(Category::factory() { name: "Hardware" }).await?,
        spare_category: create!(Category::factory() { name: "Spare" }).await?,
        unit: create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?,
        spare_unit: create!(Unit::factory() { name: "Box of 6", factor: Decimal::from(6) }).await?,
    })
}

fn product_form(name: &str, sku: &str) -> Value {
    json!({
        "name": name,
        "sku": sku,
        "barcode": null,
        "category_id": null,
        "product_type": "stocked",
        "unit_category_id": UnitCategory::COUNT,
        "stock_unit_id": Unit::PCS,
        "purchase_unit_id": Unit::PCS,
        "description": null,
    })
}

async fn member_with(s: &TwoCompanies, group: &str) -> laravel::Result<User> {
    let email = format!("{group}@groups.test");
    let user = create!(User::factory() { name: format!("Member {group}"), email: email }).await?;
    join(&s.alpha, &user).await?;
    put_in_groups(&s.alpha, &user, &[group]).await?;
    Ok(user)
}

/// Every page of the catalog with the permission it needs.
fn pages(f: &Fixture) -> Vec<(String, &'static str)> {
    vec![
        ("/alpha/products".to_owned(), "products:view"),
        (format!("/alpha/products/{}", f.product.id), "products:view"),
        ("/alpha/products/create".to_owned(), "products:create"),
        ("/alpha/categories".to_owned(), "categories:view"),
        (format!("/alpha/categories/{}", f.category.id), "categories:view"),
        ("/alpha/categories/create".to_owned(), "categories:create"),
        ("/alpha/units".to_owned(), "products:view"),
        (format!("/alpha/units/{}", f.unit.id), "products:view"),
        ("/alpha/units/create".to_owned(), "catalog:edit"),
    ]
}

/// Sends every catalog write as `user` and returns each one's status.
async fn writes(app: &Application, user: &User, f: &Fixture, tag: &str) -> Vec<(&'static str, u16)> {
    let p = f.product.id;
    let mut statuses = Vec::new();
    let mut record = |label: &'static str, status: u16| statuses.push((label, status));

    let status = app
        .post("/alpha/products")
        .acting_as(user)
        .json(product_form("New product", &format!("NEW-{tag}")))
        .await
        .status()
        .as_u16();
    record("products.store", status);
    let status = app
        .put(format!("/alpha/products/{p}"))
        .acting_as(user)
        .json(product_form("Hex bolt M8 zinc", "HB-M8"))
        .await
        .status()
        .as_u16();
    record("products.update", status);
    let status = app
        .put(format!("/alpha/products/{p}/settings"))
        .acting_as(user)
        .json(json!({ "sale_price": "12.50" }))
        .await
        .status()
        .as_u16();
    record("product_settings.update", status);
    for (label, path) in [
        ("product_company_archives.store", "company-archive"),
        ("product_archives.store", "archive"),
    ] {
        let status = app
            .post(format!("/alpha/products/{p}/{path}"))
            .acting_as(user)
            .json(json!({}))
            .await
            .status()
            .as_u16();
        record(label, status);
    }
    for (label, path) in [
        ("product_company_archives.destroy", "company-archive"),
        ("product_archives.destroy", "archive"),
    ] {
        let status = app
            .delete(format!("/alpha/products/{p}/{path}"))
            .acting_as(user)
            .json(json!({}))
            .await
            .status()
            .as_u16();
        record(label, status);
    }

    let status = app
        .post("/alpha/categories")
        .acting_as(user)
        .json(json!({ "name": format!("New {tag}"), "parent_id": null }))
        .await
        .status()
        .as_u16();
    record("categories.store", status);
    let status = app
        .put(format!("/alpha/categories/{}", f.category.id))
        .acting_as(user)
        .json(json!({ "name": "Tools", "parent_id": null }))
        .await
        .status()
        .as_u16();
    record("categories.update", status);
    let status = app
        .delete(format!("/alpha/categories/{}", f.spare_category.id))
        .acting_as(user)
        .json(json!({}))
        .await
        .status()
        .as_u16();
    record("categories.destroy", status);

    let status = app
        .post("/alpha/units")
        .acting_as(user)
        .json(json!({ "name": format!("Crate {tag}"), "unit_category_id": UnitCategory::COUNT, "factor": "24" }))
        .await
        .status()
        .as_u16();
    record("units.store", status);
    let status = app
        .put(format!("/alpha/units/{}", f.unit.id))
        .acting_as(user)
        .json(json!({ "name": "Carton of 100", "unit_category_id": UnitCategory::COUNT, "factor": "100" }))
        .await
        .status()
        .as_u16();
    record("units.update", status);
    let status = app
        .delete(format!("/alpha/units/{}", f.spare_unit.id))
        .acting_as(user)
        .json(json!({}))
        .await
        .status()
        .as_u16();
    record("units.destroy", status);

    statuses
}

#[laravel::test]
async fn each_default_group_reaches_only_the_catalog_pages_it_may(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let f = fixture(&s.alpha).await?;

    let mut wrong = Vec::new();
    for group in GROUPS {
        let user = member_with(&s, group).await?;
        for (url, permission) in pages(&f) {
            let status = app.get(&url).acting_as(&user).await.status().as_u16();
            let expected = if holds(group, permission) { 200 } else { 403 };
            if status != expected {
                wrong.push(format!("{group} GET {url}: expected {expected}, got {status}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    Ok(())
}

#[laravel::test]
async fn a_sales_only_user_cannot_see_categories(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let f = fixture(&s.alpha).await?;
    let sales = member_with(&s, "sales_manager").await?;

    app.get("/alpha/categories").acting_as(&sales).await.assert_forbidden();
    app.get(format!("/alpha/categories/{}", f.category.id))
        .acting_as(&sales)
        .await
        .assert_forbidden();
    // The menu reads these permissions: no categories:view, so no Categories entry.
    app.get("/alpha/products")
        .acting_as(&sales)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("auth.permissions", |permissions: Vec<String>| {
            permissions.contains(&"products:view".to_owned()) && !permissions.contains(&"categories:view".to_owned())
        });

    Ok(())
}

#[laravel::test]
async fn only_inventory_managers_can_write_to_the_catalog(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let f = fixture(&s.alpha).await?;

    let mut wrong = Vec::new();
    for group in GROUPS.iter().filter(|group| **group != "inventory_manager") {
        let user = member_with(&s, group).await?;
        for (action, status) in writes(&app, &user, &f, group).await {
            if status != 403 {
                wrong.push(format!("{group} {action}: expected 403, got {status}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    // Nothing changed.
    let bolt = Product::find_or_fail(f.product.id).await?;
    assert_eq!(bolt.name, "Hex bolt M8");
    assert!(bolt.active);
    assert_eq!(Product::query().count().await?, 1);
    assert_eq!(CompanyProduct::query().count().await?, 0);
    assert_eq!(Category::query().count().await?, 2);
    assert!(Unit::find(f.spare_unit.id).await?.is_some());

    let manager = member_with(&s, "inventory_manager").await?;
    for (action, status) in writes(&app, &manager, &f, "manager").await {
        assert!(
            (300..400).contains(&status),
            "inventory_manager {action}: expected a redirect, got {status}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_super_admin_can_manage_the_catalog_without_any_group(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let f = fixture(&s.alpha).await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;

    for (url, _) in pages(&f) {
        app.get(&url).acting_as(&admin).await.assert_ok();
    }
    for (action, status) in writes(&app, &admin, &f, "super").await {
        assert!(
            (300..400).contains(&status),
            "super admin {action}: expected a redirect, got {status}"
        );
    }
    assert_eq!(Product::find_or_fail(f.product.id).await?.name, "Hex bolt M8 zinc");

    Ok(())
}

#[laravel::test]
async fn without_catalog_edit_nobody_sets_the_shared_price(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let f = fixture(&s.alpha).await?;
    let form = || {
        let mut form = product_form("Hex bolt M8", "HB-M8");
        form["sale_price"] = json!("12.50");
        form
    };

    for group in GROUPS.iter().filter(|group| !holds(group, "catalog:edit")) {
        let user = member_with(&s, group).await?;
        app.put(format!("/alpha/products/{}", f.product.id))
            .acting_as(&user)
            .json(form())
            .await
            .assert_forbidden();
    }
    let product = Product::find_or_fail(f.product.id).await?;
    assert_eq!(product.sale_price, None);
    assert_eq!(product.price_currency, None);

    let manager = member_with(&s, "inventory_manager").await?;
    app.put(format!("/alpha/products/{}", f.product.id))
        .acting_as(&manager)
        .json(form())
        .await
        .assert_redirect();
    assert_eq!(
        Product::find_or_fail(f.product.id).await?.sale_price,
        Some("12.50".parse::<Decimal>()?)
    );

    Ok(())
}
