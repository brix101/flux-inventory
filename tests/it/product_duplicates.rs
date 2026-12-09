//! Duplicate product: `/{company}/products/create?from={product}` opens the new-product form
//! prefilled from another product, and nothing is saved until Create.

use crate::support::{
    TwoCompanies, assert_cannot_reach, entries, join, put_in_groups, set_price_here, two_companies, use_currency,
};
use app::models::{AuditLog, Category, Company, Group, GroupPermission, GroupUser, Product, Unit, UnitCategory, User};
use laravel::model::{create, joined, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Both members can manage the catalog in their own company.
async fn managers() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager"]).await?;
    Ok(s)
}

/// An Alpha member with exactly these permissions, through a group of their own.
async fn member_with(s: &TwoCompanies, email: &str, permissions: &[&str]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Pat Partial", email: email }).await?;
    join(&s.alpha, &user).await?;
    let group = create!(Group {
        company_id: s.alpha.id,
        name: "Partial",
        level: 0,
    })
    .await?;
    for permission in permissions {
        create!(GroupPermission {
            group_id: group.id,
            permission: *permission,
        })
        .await?;
    }
    group
        .users()
        .attach((&user, joined!(GroupUser { company_id: s.alpha.id })))
        .await?;
    Ok(user)
}

/// A sack of 25 kg: a Weight unit that isn't the reference, so the copy's units are clearly copied.
async fn sack() -> laravel::Result<Unit> {
    create!(Unit::factory() {
        unit_category_id: UnitCategory::WEIGHT,
        name: "Sack of 25 kg",
        factor: Decimal::from(25),
    })
    .await
}

/// Rice owned by `owner`: Weight, kept in kg and bought by the sack, with a category, a barcode,
/// a description and a shared price in `currency`.
async fn rice(owner: &Company, currency: &str) -> laravel::Result<Product> {
    let grains = create!(Category::factory() { name: "Grains" }).await?;
    let sack = sack().await?;
    create!(Product::factory() {
        name: "Jasmine rice",
        sku: "RICE-J",
        barcode: Some("4800000000017"),
        owner_company: owner,
        category_id: Some(grains.id),
        unit_category_id: UnitCategory::WEIGHT,
        stock_unit_id: Unit::KG,
        purchase_unit_id: sack.id,
        description: Some("Long grain, fragrant."),
        price_currency: Some(currency),
        sale_price: Some("62.5".parse::<Decimal>()?),
    })
    .await
}

fn copy_url(company: &str, product: &Product) -> String {
    format!("/{company}/products/create?from={}", product.id)
}

#[laravel::test]
async fn the_form_is_prefilled_from_the_product_without_its_codes_or_image(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let rice = rice(&s.alpha, "PHP").await?;

    app.get(copy_url("alpha", &rice))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("products/Form")
        .equals("product", Value::Null)
        .equals("settings", Value::Null)
        .equals("copy.name", "Jasmine rice (copy)")
        .equals("copy.type", "stocked")
        .equals("copy.categoryId", rice.category_id.expect("a category"))
        .equals("copy.unitCategoryId", UnitCategory::WEIGHT)
        .equals("copy.stockUnitId", Unit::KG)
        .equals("copy.purchaseUnitId", rice.purchase_unit_id)
        .equals("copy.description", "Long grain, fragrant.")
        .equals("copy.salePrice", "62.5000")
        .missing("copy.sku")
        .missing("copy.barcode")
        .missing("copy.imageUrl")
        .missing("copy.id");

    Ok(())
}

#[laravel::test]
async fn the_shared_price_is_copied_only_in_this_companys_currency(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let rice = rice(&s.alpha, "USD").await?;

    app.get(copy_url("alpha", &rice))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("copy.salePrice", Value::Null);

    // Beta keeps its books in dollars: there the same price is the one used, so it's copied.
    use_currency(&s.beta, "USD").await?;
    app.get(copy_url("beta", &rice))
        .acting_as(&s.beta_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("copy.salePrice", "62.5000");

    Ok(())
}

#[laravel::test]
async fn opening_the_copy_saves_nothing(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let rice = rice(&s.alpha, "PHP").await?;
    let products = Product::query().count().await?;
    let logs = AuditLog::query().count().await?;

    app.get(copy_url("alpha", &rice))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok();

    assert_eq!(Product::query().count().await?, products, "no product until Create");
    assert_eq!(AuditLog::query().count().await?, logs, "no history entry until Create");

    Ok(())
}

#[laravel::test]
async fn duplicating_needs_products_create(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // An Inventory User views products but can't add them.
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    let rice = rice(&s.alpha, "PHP").await?;

    app.get(copy_url("alpha", &rice))
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn duplicating_needs_products_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let creator = member_with(&s, "creator@member.test", &["products:create"]).await?;
    let rice = rice(&s.alpha, "PHP").await?;

    app.get(copy_url("alpha", &rice))
        .acting_as(&creator)
        .await
        .assert_forbidden();
    // Without `from` they still get the blank form.
    app.get("/alpha/products/create")
        .acting_as(&creator)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("copy", Value::Null);

    let viewer = member_with(&s, "both@member.test", &["products:create", "products:view"]).await?;
    app.get(copy_url("alpha", &rice))
        .acting_as(&viewer)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("copy.name", "Jasmine rice (copy)");

    Ok(())
}

#[laravel::test]
async fn an_unknown_product_is_not_found_and_a_bad_id_gives_a_blank_form(app: Application) -> laravel::Result<()> {
    let s = managers().await?;

    app.get("/alpha/products/create?from=999999")
        .acting_as(&s.alpha_user)
        .await
        .assert_not_found();

    app.get("/alpha/products/create?from=abc")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("copy", Value::Null);

    Ok(())
}

#[laravel::test]
async fn another_companys_product_is_copied_without_any_company_settings(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    // Beta's product, with no shared price, and its own price, cost, reorder level and purchase
    // unit in both companies.
    let mut rice = rice(&s.beta, "PHP").await?;
    app::audit::transaction(async || {
        update!(rice {
            sale_price: None::<Decimal>,
            price_currency: None::<String>,
        })
        .await?;
        Ok(())
    })
    .await?;
    for (user, code) in [(&s.alpha_user, "alpha"), (&s.beta_user, "beta")] {
        app.put(format!("/{code}/products/{}/settings", rice.id))
            .acting_as(user)
            .json(json!({
                "average_cost": "40",
                "sale_price": "75",
                "reorder_level": "100",
                "purchase_unit_id": Unit::KG,
            }))
            .await
            .assert_redirect();
    }
    set_price_here(&app, &s.alpha_user, "alpha", &rice, json!("80")).await;

    app.get(copy_url("alpha", &rice))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("copy.name", "Jasmine rice (copy)")
        .equals("copy.purchaseUnitId", rice.purchase_unit_id)
        .equals("copy.salePrice", Value::Null)
        .equals("settings", Value::Null)
        .missing("copy.averageCost")
        .missing("copy.reorderLevel");

    Ok(())
}

#[laravel::test]
async fn a_long_name_is_cut_by_characters_to_fit_with_copy(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let name = "é".repeat(255);
    let long = create!(Product::factory() { name: &name, sku: "LONG-1", owner_company: &s.alpha }).await?;

    let mut copied = String::new();
    app.get(copy_url("alpha", &long))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("copy.name", |value: String| {
            copied = value;
            true
        });

    assert_eq!(copied.chars().count(), 255);
    assert_eq!(copied, format!("{} (copy)", "é".repeat(248)));

    Ok(())
}

#[laravel::test]
async fn the_created_copy_is_owned_by_the_current_company(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let rice = rice(&s.alpha, "PHP").await?;

    // Beta duplicates Alpha's product and creates it with a SKU of its own.
    let mut copy = Value::Null;
    app.get(copy_url("beta", &rice))
        .acting_as(&s.beta_user)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("copy", |value: Value| {
            copy = value;
            true
        });
    app.post("/beta/products")
        .acting_as(&s.beta_user)
        .json(json!({
            "name": copy["name"],
            "sku": "RICE-J2",
            "barcode": null,
            "category_id": copy["categoryId"],
            "product_type": copy["type"],
            "unit_category_id": copy["unitCategoryId"],
            "stock_unit_id": copy["stockUnitId"],
            "purchase_unit_id": copy["purchaseUnitId"],
            "description": copy["description"],
            "sale_price": copy["salePrice"],
        }))
        .await
        .assert_redirect();

    let created = Product::query()
        .filter(Product::sku.eq("RICE-J2"))
        .first_or_fail()
        .await?;
    assert_eq!(created.name, "Jasmine rice (copy)");
    assert_eq!(created.owner_company_id, s.beta.id);
    assert_eq!(created.purchase_unit_id, rice.purchase_unit_id);
    assert_eq!(created.barcode, None);
    let logs = entries("product", created.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].event, "created", "the usual product.created entry");
    assert_eq!(logs[0].company_id, Some(s.beta.id));
    assert_eq!(logs[0].owner_company_id, Some(s.beta.id));
    // The original is untouched.
    assert_eq!(Product::find_or_fail(rice.id).await?.owner_company_id, s.alpha.id);

    Ok(())
}

#[laravel::test]
async fn another_company_cannot_be_reached_through_a_copy(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let rice = rice(&s.alpha, "PHP").await?;

    assert_cannot_reach(&app, &s.alpha_user, &copy_url("beta", &rice)).await;

    Ok(())
}
