use crate::support;

use crate::support::{join, put_in_groups, two_companies};
use app::models::{AuditLog, Company, CompanyProduct, Product, Unit, UnitCategory, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::json;

async fn unit(name: &str, category: i64, factor: &str) -> laravel::Result<Unit> {
    create!(Unit::factory() {
        name: name,
        unit_category_id: category,
        factor: factor.parse::<Decimal>().unwrap(),
    })
    .await
}

async fn reload(unit: &Unit) -> laravel::Result<Unit> {
    Unit::query().filter(Unit::id.eq(unit.id)).first_or_fail().await
}

/// An Alpha member in the Inventory Manager group, which holds `catalog:edit`.
async fn manager(company: &Company) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Ivy Manager", email: "ivy@manager.test" }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, &["inventory_manager"]).await?;
    Ok(user)
}

fn form(name: &str, category: i64, factor: &str) -> serde_json::Value {
    json!({ "name": name, "unit_category_id": category, "factor": factor })
}

// --- List and record page -----------------------------------------------------------------

#[laravel::test]
async fn the_list_shows_units_by_category_with_the_reference_first(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_own"]).await?;
    unit("Box of 100", UnitCategory::COUNT, "100").await?;
    unit("Box of 12", UnitCategory::COUNT, "12").await?;

    app.get("/alpha/units")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("units/Index")
        .has_count("units.data", 6)
        .has_count("unitCategories", 4)
        .equals("units.data.0.name", "pcs")
        .equals("units.data.0.isReference", true)
        .equals("units.data.0.unitCategoryName", "Count")
        .equals("units.data.1.name", "Box of 12")
        .equals("units.data.1.factor", "12")
        .equals("units.data.2.name", "Box of 100")
        .equals("units.data.3.name", "kg");

    app.get(format!("/alpha/units?category={}", UnitCategory::WEIGHT))
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .has_count("units.data", 1)
        .equals("units.data.0.name", "kg");
    app.get("/alpha/units?search=BOX")
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .has_count("units.data", 2)
        .equals("filters.search", "BOX");

    Ok(())
}

#[laravel::test]
async fn viewing_units_needs_products_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let box_of_100 = unit("Box of 100", UnitCategory::COUNT, "100").await?;

    app.get("/alpha/units")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    app.get(format!("/alpha/units/{}", box_of_100.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    app.get(format!("/alpha/units/{}", box_of_100.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("units/Form")
        .equals("unit.name", "Box of 100")
        .equals("unit.factor", "100")
        .equals("inUse", false)
        .equals("unitCategories.0.referenceUnit", "pcs");

    Ok(())
}

// --- Creating -----------------------------------------------------------------------------

#[laravel::test]
async fn a_catalog_editor_adds_a_unit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;

    app.post("/alpha/units")
        .acting_as(&admin)
        .json(form(" g ", UnitCategory::WEIGHT, "0.001"))
        .await
        .assert_redirect();

    let gram = Unit::query().filter(Unit::name.eq("g")).first_or_fail().await?;
    assert_eq!(gram.unit_category_id, UnitCategory::WEIGHT);
    assert_eq!(
        gram.factor.to_string(),
        "0.001000",
        "stored exactly at the column's scale"
    );
    assert!(!gram.is_reference, "a new unit is never a reference unit");

    Ok(())
}

#[laravel::test]
async fn adding_a_unit_needs_catalog_edit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;

    app.get("/alpha/units/create")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    app.post("/alpha/units")
        .acting_as(&s.alpha_user)
        .json(form("g", UnitCategory::WEIGHT, "0.001"))
        .await
        .assert_forbidden();
    assert!(Unit::query().filter(Unit::name.eq("g")).first().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn bad_factors_names_and_categories_are_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    unit("Box of 12", UnitCategory::COUNT, "12").await?;

    for factor in ["0", "-1", "0.0000001", "100000000", "abc"] {
        app.post("/alpha/units")
            .acting_as(&admin)
            .json(form("Odd", UnitCategory::COUNT, factor))
            .await
            .assert_invalid(&["factor"]);
    }
    app.post("/alpha/units")
        .acting_as(&admin)
        .json(form("BOX OF 12", UnitCategory::COUNT, "12"))
        .await
        .assert_invalid(&["name"]);
    app.post("/alpha/units")
        .acting_as(&admin)
        .json(form("PCS", UnitCategory::COUNT, "1"))
        .await
        .assert_invalid(&["name"]);
    app.post("/alpha/units")
        .acting_as(&admin)
        .json(form("Crate", 999, "6"))
        .await
        .assert_invalid(&["unit_category_id"]);

    app.post("/alpha/units")
        .acting_as(&admin)
        .json(form("Tiny", UnitCategory::WEIGHT, "0.000001"))
        .await
        .assert_redirect();

    Ok(())
}

// --- Changing and deleting ----------------------------------------------------------------

#[laravel::test]
async fn a_reference_unit_cannot_be_changed_or_deleted(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let pcs = Unit::find(Unit::PCS).await?.unwrap();

    app.put(format!("/alpha/units/{}", pcs.id))
        .acting_as(&admin)
        .json(form("Pieces", UnitCategory::COUNT, "1"))
        .await
        .assert_invalid(&["unit"]);
    app.delete(format!("/alpha/units/{}", pcs.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_invalid(&["unit"]);

    let pcs = reload(&pcs).await?;
    assert_eq!(pcs.name, "pcs");
    assert!(pcs.is_reference);

    Ok(())
}

#[laravel::test]
async fn changing_the_factor_or_category_of_a_unit_in_use_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let box_of_100 = unit("Box of 100", UnitCategory::COUNT, "100").await?;
    create!(Product::factory() { purchase_unit_id: box_of_100.id }).await?;
    let url = format!("/alpha/units/{}", box_of_100.id);

    app.put(&url)
        .acting_as(&admin)
        .json(form("Box of 100", UnitCategory::COUNT, "50"))
        .await
        .assert_invalid(&["factor"]);
    app.put(&url)
        .acting_as(&admin)
        .json(form("Box of 100", UnitCategory::WEIGHT, "100"))
        .await
        .assert_invalid(&["factor"]);
    assert_eq!(reload(&box_of_100).await?.factor, Decimal::from(100));

    // The name may change, and the same factor written another way isn't a change.
    app.put(&url)
        .acting_as(&admin)
        .json(form("Carton of 100", UnitCategory::COUNT, "100.000"))
        .await
        .assert_redirect();
    assert_eq!(reload(&box_of_100).await?.name, "Carton of 100");

    app.get(&url)
        .acting_as(&admin)
        .await
        .assert_inertia()
        .equals("inUse", true);

    Ok(())
}

#[laravel::test]
async fn an_unused_unit_can_change_its_factor(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let box_of_100 = unit("Box of 100", UnitCategory::COUNT, "100").await?;
    let before = unit_logs(&box_of_100).await?.len();

    app.put(format!("/alpha/units/{}", box_of_100.id))
        .acting_as(&admin)
        .json(form("Box of 50", UnitCategory::COUNT, "50"))
        .await
        .assert_redirect();

    assert_eq!(reload(&box_of_100).await?.factor, Decimal::from(50));
    let logs = unit_logs(&box_of_100).await?;
    assert_eq!(logs.len(), before + 1, "one save, one entry");
    let log = logs.last().unwrap();
    assert_eq!(log.company_id, Some(s.alpha.id));
    let factor = log.changes.0.iter().find(|c| c.field == "Factor").unwrap();
    assert_eq!(
        (factor.old.as_deref(), factor.new.as_deref()),
        (Some("100"), Some("50"))
    );

    Ok(())
}

#[laravel::test]
async fn a_unit_in_use_cannot_be_deleted(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let on_product = unit("Box of 100", UnitCategory::COUNT, "100").await?;
    let on_settings = unit("Box of 12", UnitCategory::COUNT, "12").await?;
    let unused = unit("Box of 6", UnitCategory::COUNT, "6").await?;
    create!(Product::factory() { stock_unit_id: on_product.id }).await?;
    let product = Product::factory().create().await?;
    create!(CompanyProduct::factory() {
        company_id: s.beta.id,
        product_id: product.id,
        purchase_unit_id: Some(on_settings.id),
    })
    .await?;

    for used in [&on_product, &on_settings] {
        app.delete(format!("/alpha/units/{}", used.id))
            .acting_as(&admin)
            .json(json!({}))
            .await
            .assert_invalid(&["unit"]);
        assert!(Unit::find(used.id).await?.is_some());
    }

    app.delete(format!("/alpha/units/{}", unused.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect_to("/alpha/units");
    assert!(Unit::find(unused.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn changing_or_deleting_a_unit_needs_catalog_edit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let box_of_100 = unit("Box of 100", UnitCategory::COUNT, "100").await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user", "purchase_manager"]).await?;
    let url = format!("/alpha/units/{}", box_of_100.id);

    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(form("Box of 50", UnitCategory::COUNT, "50"))
        .await
        .assert_forbidden();
    app.delete(&url)
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert_eq!(reload(&box_of_100).await?.name, "Box of 100");

    Ok(())
}

// --- Companies ----------------------------------------------------------------------------

#[laravel::test]
async fn units_are_shared_but_only_reached_through_your_own_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_user"]).await?;
    let box_of_100 = unit("Box of 100", UnitCategory::COUNT, "100").await?;

    app.get(format!("/beta/units/{}", box_of_100.id))
        .acting_as(&s.beta_user)
        .await
        .assert_ok();

    support::assert_cannot_reach(&app, &s.alpha_user, "/beta/units").await;
    support::assert_cannot_reach(&app, &s.alpha_user, &format!("/beta/units/{}", box_of_100.id)).await;
    app.put(format!("/beta/units/{}", box_of_100.id))
        .acting_as(&s.alpha_user)
        .json(form("Box of 50", UnitCategory::COUNT, "50"))
        .await
        .assert_forbidden();
    app.post("/beta/units")
        .acting_as(&s.alpha_user)
        .json(form("g", UnitCategory::WEIGHT, "0.001"))
        .await
        .assert_forbidden();
    assert_eq!(reload(&box_of_100).await?.factor, Decimal::from(100));

    Ok(())
}

async fn unit_logs(unit: &Unit) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::record_type.eq("unit") & AuditLog::record_id.eq(unit.id))
        .order_by(AuditLog::id)
        .get()
        .await
}
