//! The tester's Sprint 5 checks beyond the developers' own: company isolation of settings,
//! history (no-op and refused saves write nothing), crafted input and edge cases.

use crate::support::{TwoCompanies, page_history, product, put_in_groups, two_companies, use_currency};
use app::models::{AuditLog, Category, CompanyProduct, Product, Unit, UnitCategory, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Both members manage the catalog and read the Audit log in their own company.
async fn managers() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    put_in_groups(
        &s.alpha,
        &s.alpha_user,
        &["inventory_manager", app::access::ADMINISTRATOR],
    )
    .await?;
    put_in_groups(
        &s.beta,
        &s.beta_user,
        &["inventory_manager", app::access::ADMINISTRATOR],
    )
    .await?;
    Ok(s)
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

fn with(mut form: Value, changes: Value) -> Value {
    for (key, value) in changes.as_object().expect("an object") {
        form[key] = value.clone();
    }
    form
}

fn settings_form(changes: Value) -> Value {
    with(
        json!({ "average_cost": null, "sale_price": null, "reorder_level": null, "purchase_unit_id": null }),
        changes,
    )
}

async fn audit_count() -> laravel::Result<u64> {
    AuditLog::query().count().await
}

async fn product_entries(product: &Product) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::subject_type.eq("product") & AuditLog::subject_id.eq(product.id))
        .order_by(AuditLog::id)
        .get()
        .await
}

async fn audit_log(app: &Application, user: &User, code: &str, query: &str) -> Vec<Value> {
    let page = app
        .get(format!("/{code}/settings/audit{query}"))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia();
    page.prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("a list of entries")
}

fn skus(page: &Value) -> Vec<String> {
    page.as_array()
        .expect("rows")
        .iter()
        .map(|row| row["sku"].as_str().unwrap_or_default().to_owned())
        .collect()
}

async fn listed(app: &Application, user: &User, url: &str) -> Vec<String> {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    skus(page.prop("products.data").expect("products"))
}

// --- Isolation ----------------------------------------------------------------------------

#[laravel::test]
async fn opening_a_product_never_set_up_here_writes_nothing(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let before = audit_count().await?;

    page_history(&app, &s.beta_user, format!("/beta/products/{}", bolt.id)).await;
    listed(&app, &s.beta_user, "/beta/products?status=all").await;
    // Showing a product that isn't hidden needs no row either.
    app.delete(format!("/beta/products/{}/company-archive", bolt.id))
        .acting_as(&s.beta_user)
        .await
        .assert_redirect();
    // Nor does saving settings that are all still the defaults.
    app.put(format!("/beta/products/{}/settings", bolt.id))
        .acting_as(&s.beta_user)
        .json(settings_form(json!({ "average_cost": "0.0000" })))
        .await
        .assert_redirect();

    assert_eq!(CompanyProduct::query().count().await?, 0);
    assert_eq!(audit_count().await?, before);

    Ok(())
}

#[laravel::test]
async fn beta_cannot_read_or_change_alphas_settings_hide_state_or_history(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let alpha_page = format!("/alpha/products/{}", bolt.id);

    app.put(format!("{alpha_page}/settings"))
        .acting_as(&s.alpha_user)
        .json(settings_form(
            json!({ "sale_price": "12.5", "average_cost": "8.25", "reorder_level": "20" }),
        ))
        .await
        .assert_redirect();
    app.post(format!("{alpha_page}/company-archive"))
        .acting_as(&s.alpha_user)
        .await
        .assert_redirect();

    // Beta's page and list show its own defaults: not hidden, no price, no Alpha history.
    let beta_page = format!("/beta/products/{}", bolt.id);
    app.get(&beta_page)
        .acting_as(&s.beta_user)
        .await
        .assert_inertia()
        .equals("settings.active", true)
        .equals("settings.salePrice", Value::Null)
        .equals("settings.averageCost", "0.0000")
        .equals("settings.reorderLevel", Value::Null);
    app.get("/beta/products")
        .acting_as(&s.beta_user)
        .await
        .assert_inertia()
        .equals("products.data.0.status", "active")
        .equals("products.data.0.salePrice", Value::Null);
    let history = page_history(&app, &s.beta_user, beta_page.clone()).await;
    assert!(
        history.iter().all(|entry| entry["recordType"] == "product"),
        "only shared entries on Beta's page: {history:#?}"
    );
    for query in ["", "?record_type=product_settings", "?event=product.hidden"] {
        assert!(
            audit_log(&app, &s.beta_user, "beta", query)
                .await
                .iter()
                .all(|entry| { entry["recordType"] != "product_settings" && entry["event"] != "product.hidden" }),
            "Beta's Audit log {query} shows nothing of Alpha's settings"
        );
    }

    // Beta's own save touches only Beta's row, whatever company id the body claims.
    app.put(format!("{beta_page}/settings"))
        .acting_as(&s.beta_user)
        .json(settings_form(
            json!({ "sale_price": "99", "company_id": s.alpha.id, "product_id": 999_999, "active": false }),
        ))
        .await
        .assert_redirect();
    let alpha_row = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("Alpha's row");
    assert_eq!(alpha_row.sale_price, Some("12.5".parse::<Decimal>()?));
    assert!(!alpha_row.active);
    let beta_row = CompanyProduct::for_company(s.beta.id, bolt.id)
        .await?
        .expect("Beta's row");
    assert_eq!(beta_row.sale_price, Some(Decimal::from(99)));
    assert!(beta_row.active, "`active` in the body is ignored");

    // Beta's member can't reach Alpha's URLs for the same product at all.
    for path in ["", "/settings", "/company-archive"] {
        let url = format!("{alpha_page}{path}");
        let status = match path {
            "" => app.get(&url).acting_as(&s.beta_user).await.status().as_u16(),
            "/settings" => app
                .put(&url)
                .acting_as(&s.beta_user)
                .json(settings_form(json!({ "sale_price": "1" })))
                .await
                .status()
                .as_u16(),
            _ => app.delete(&url).acting_as(&s.beta_user).await.status().as_u16(),
        };
        assert_eq!(status, 403, "{url}");
    }
    let alpha_row = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("Alpha's row");
    assert_eq!(alpha_row.sale_price, Some("12.5".parse::<Decimal>()?));
    assert!(!alpha_row.active);

    Ok(())
}

#[laravel::test]
async fn a_shared_edit_shows_on_every_companys_page_but_only_in_the_editing_companys_log(
    app: Application,
) -> laravel::Result<()> {
    let s = managers().await?;

    // Created through Alpha: logged in Alpha, shown on Beta's page.
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(product_form("Hex bolt M8", "HB-M8"))
        .await
        .assert_redirect();
    let bolt = Product::query()
        .filter(Product::name.eq("Hex bolt M8"))
        .first_or_fail()
        .await?;
    let created = &product_entries(&bolt).await?[0];
    assert_eq!(
        (created.event.as_str(), created.company_id),
        ("created", Some(s.alpha.id))
    );

    let hardware = create!(Category::factory() { name: "Hardware" }).await?;
    let pack = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    app.put(format!("/alpha/categories/{}", hardware.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Tools", "parent_id": null }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/units/{}", pack.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Carton of 100", "unit_category_id": UnitCategory::COUNT, "factor": "100" }))
        .await
        .assert_redirect();

    for (url, record_type) in [
        (format!("/beta/products/{}", bolt.id), "product"),
        (format!("/beta/categories/{}", hardware.id), "category"),
        (format!("/beta/units/{}", pack.id), "unit"),
    ] {
        let history = page_history(&app, &s.beta_user, url.clone()).await;
        let entry = history
            .iter()
            .find(|entry| entry["recordType"] == record_type)
            .unwrap_or_else(|| panic!("Alpha's edit shows on {url}"));
        assert_eq!(entry["userName"], "Mia Member");
        assert!(entry.get("companyId").is_none() && entry.get("companyName").is_none());

        assert!(
            audit_log(&app, &s.beta_user, "beta", &format!("?record_type={record_type}"))
                .await
                .is_empty(),
            "Beta's Audit log doesn't list Alpha's {record_type} edit"
        );
        assert!(
            !audit_log(&app, &s.alpha_user, "alpha", &format!("?record_type={record_type}"))
                .await
                .is_empty(),
            "Alpha's Audit log lists its {record_type} edit"
        );
    }

    Ok(())
}

// --- History: one entry per change, none for no-ops or refusals ---------------------------

#[laravel::test]
async fn saving_a_product_unchanged_writes_no_history(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let category = create!(Category::factory() { name: "Hardware" }).await?;
    let form = with(
        product_form("Hex bolt M8", "HB-M8"),
        json!({ "barcode": "4800123", "category_id": category.id, "description": "Zinc plated." }),
    );
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(form.clone())
        .await
        .assert_redirect();
    let bolt = Product::query()
        .filter(Product::name.eq("Hex bolt M8"))
        .first_or_fail()
        .await?;
    let before = product_entries(&bolt).await?.len();
    // The page sends back the SKU it shows: the automatic one.
    let form = with(form, json!({ "sku": bolt.sku }));

    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .json(form)
        .await
        .assert_redirect();
    // An empty barcode or description is the same as none.
    let plain = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    let plain_before = product_entries(&plain).await?.len();
    app.put(format!("/alpha/products/{}", plain.id))
        .acting_as(&s.alpha_user)
        .json(with(
            product_form("Hex nut M8", "HN-M8"),
            json!({ "barcode": "", "description": "" }),
        ))
        .await
        .assert_redirect();

    assert_eq!(product_entries(&bolt).await?.len(), before);
    assert_eq!(product_entries(&plain).await?.len(), plain_before);

    Ok(())
}

#[laravel::test]
async fn resaving_settings_as_the_page_shows_them_writes_no_history(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let url = format!("/alpha/products/{}", bolt.id);

    app.put(format!("{url}/settings"))
        .acting_as(&s.alpha_user)
        .json(settings_form(
            json!({ "sale_price": "12.5", "average_cost": "8.25", "reorder_level": "20", "purchase_unit_id": Unit::PCS }),
        ))
        .await
        .assert_redirect();
    let before = product_entries(&bolt).await?.len();

    // The page sends back what it was given: the stored scale.
    let page = app.get(&url).acting_as(&s.alpha_user).await.assert_inertia();
    let settings = page.prop("settings").cloned().expect("settings");
    assert_eq!(settings["salePrice"], "12.5000");
    app.put(format!("{url}/settings"))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({
            "sale_price": settings["salePrice"],
            "average_cost": settings["averageCost"],
            "reorder_level": settings["reorderLevel"],
            "purchase_unit_id": settings["purchaseUnitId"],
        })))
        .await
        .assert_redirect();
    // And the same values typed another way.
    app.put(format!("{url}/settings"))
        .acting_as(&s.alpha_user)
        .json(settings_form(
            json!({ "sale_price": "12.50", "average_cost": "8.250", "reorder_level": "20.0", "purchase_unit_id": Unit::PCS }),
        ))
        .await
        .assert_redirect();

    let after = product_entries(&bolt).await?;
    assert_eq!(
        after.len(),
        before,
        "no-op saves wrote: {:#?}",
        after[before..].iter().map(|log| &log.changes.0).collect::<Vec<_>>()
    );

    Ok(())
}

#[laravel::test]
async fn archiving_or_hiding_twice_writes_one_entry(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let before = product_entries(&bolt).await?.len();

    for path in ["archive", "archive", "company-archive", "company-archive"] {
        app.post(format!("/alpha/products/{}/{path}", bolt.id))
            .acting_as(&s.alpha_user)
            .await
            .assert_redirect();
    }
    let events: Vec<String> = product_entries(&bolt).await?[before..]
        .iter()
        .map(|log| log.event.clone())
        .collect();
    assert_eq!(events, ["product.archived", "product.hidden"]);

    Ok(())
}

#[laravel::test]
async fn refused_saves_write_no_history(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let delivery = create!(Product::factory().service() { name: "Delivery", sku: "SRV-DEL" }).await?;
    let pack = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    create!(Product::factory() { purchase_unit_id: pack.id }).await?;
    let hardware = create!(Category::factory() { name: "Hardware" }).await?;
    let fasteners = create!(Category::factory() { name: "Fasteners", parent_id: Some(hardware.id) }).await?;
    let before = audit_count().await?;
    let products_before = Product::query().count().await?;

    let alpha = &s.alpha_user;
    app.put(format!("/alpha/products/{}", delivery.id))
        .acting_as(alpha)
        .json(with(
            product_form("Renamed", "hb-m8"),
            json!({ "product_type": "service", "barcode": "bad-barcode" }),
        ))
        .await
        .assert_invalid(&["barcode"]);
    app.post("/alpha/products")
        .acting_as(alpha)
        .json(with(
            product_form("Copy", "COPY-1"),
            json!({ "stock_unit_id": Unit::KG }),
        ))
        .await
        .assert_invalid(&["stock_unit_id"]);
    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(alpha)
        .json(with(
            product_form("Renamed", "HB-M8"),
            json!({ "stock_unit_id": Unit::KG }),
        ))
        .await
        .assert_invalid(&["stock_unit_id"]);
    app.put(format!("/alpha/products/{}/settings", delivery.id))
        .acting_as(alpha)
        .json(settings_form(json!({ "sale_price": "350", "reorder_level": "0" })))
        .await
        .assert_invalid(&["reorder_level"]);
    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(alpha)
        .json(settings_form(json!({ "sale_price": "1.23456" })))
        .await
        .assert_invalid(&["sale_price"]);
    app.put(format!("/alpha/categories/{}", hardware.id))
        .acting_as(alpha)
        .json(json!({ "name": "Tools", "parent_id": fasteners.id }))
        .await
        .assert_invalid(&["parent_id"]);
    app.delete(format!("/alpha/categories/{}", hardware.id))
        .acting_as(alpha)
        .json(json!({}))
        .await
        .assert_invalid(&["category"]);
    app.put(format!("/alpha/units/{}", pack.id))
        .acting_as(alpha)
        .json(json!({ "name": "Box of 50", "unit_category_id": UnitCategory::COUNT, "factor": "50" }))
        .await
        .assert_invalid(&["factor"]);
    app.delete(format!("/alpha/units/{}", Unit::KG))
        .acting_as(alpha)
        .json(json!({}))
        .await
        .assert_invalid(&["unit"]);

    assert_eq!(audit_count().await?, before);
    assert_eq!(Product::query().count().await?, products_before);
    assert_eq!(Product::find_or_fail(bolt.id).await?.name, "Hex bolt M8");
    assert_eq!(Category::find_or_fail(hardware.id).await?.name, "Hardware");
    assert_eq!(Unit::find_or_fail(pack.id).await?.name, "Box of 100");
    assert!(CompanyProduct::query().count().await? == 0);

    Ok(())
}

#[laravel::test]
async fn renaming_a_unit_in_use_logs_only_the_name(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let pack = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    create!(Product::factory() { purchase_unit_id: pack.id }).await?;

    app.put(format!("/alpha/units/{}", pack.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Carton of 100", "unit_category_id": UnitCategory::COUNT, "factor": "100.000" }))
        .await
        .assert_redirect();

    let log = AuditLog::query()
        .filter(AuditLog::record_type.eq("unit") & AuditLog::record_id.eq(pack.id))
        .order_by(AuditLog::id.desc())
        .first_or_fail()
        .await?;
    let fields: Vec<&str> = log.changes.0.iter().map(|change| change.field.as_str()).collect();
    assert_eq!(fields, ["Name"]);

    Ok(())
}

// --- Codes --------------------------------------------------------------------------------

#[laravel::test]
async fn an_empty_barcode_is_stored_as_none_and_never_clashes(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    for (name, sku) in [("Hex bolt M8", "HB-M8"), ("Hex nut M8", "HN-M8")] {
        app.post("/alpha/products")
            .acting_as(&s.alpha_user)
            .json(with(product_form(name, sku), json!({ "barcode": "  " })))
            .await
            .assert_redirect();
    }
    assert!(Product::query().get().await?.iter().all(|p| p.barcode.is_none()));

    // Barcodes are compared as typed (case-sensitive, by decision), after trimming.
    app.put(format!(
        "/alpha/products/{}",
        Product::query()
            .filter(Product::name.eq("Hex bolt M8"))
            .first_or_fail()
            .await?
            .id
    ))
    .acting_as(&s.alpha_user)
    .json(with(
        product_form("Hex bolt M8", "HB-M8"),
        json!({ "barcode": "ABC123" }),
    ))
    .await
    .assert_redirect();
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(with(product_form("Washer", "WS-8"), json!({ "barcode": " ABC123 " })))
        .await
        .assert_invalid_messages(&[("barcode", "Already used by Hex bolt M8")]);
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(with(product_form("Washer", "WS-8"), json!({ "barcode": "abc123" })))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn text_limits_are_enforced_and_a_sent_sku_is_ignored(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let post = |form: Value| app.post("/alpha/products").acting_as(&s.alpha_user).json(form);

    post(product_form(&"N".repeat(256), "LONG-NAME"))
        .await
        .assert_invalid(&["name"]);
    post(with(
        product_form("Long barcode", "LB-1"),
        json!({ "barcode": "1".repeat(65) }),
    ))
    .await
    .assert_invalid(&["barcode"]);
    post(with(
        product_form("Long text", "LT-1"),
        json!({ "description": "d".repeat(5001) }),
    ))
    .await
    .assert_invalid(&["description"]);
    assert_eq!(Product::query().count().await?, 0);

    // The SKU is read-only: an update sending a blank, too long or clashing one (Unicode case
    // included) saves the other fields and keeps the SKU.
    let first = product(&s.alpha, "Ñandú", "ÑANDÚ-1").await?;
    let second = product(&s.alpha, "Ñandú copy", "SECOND-1").await?;
    for sku in ["   ".to_owned(), "S".repeat(65), "ñandú-1".to_owned()] {
        app.put(format!("/alpha/products/{}", second.id))
            .acting_as(&s.alpha_user)
            .json(product_form("Ñandú copy", &sku))
            .await
            .assert_redirect();
    }
    assert_eq!(Product::find_or_fail(first.id).await?.sku, "ÑANDÚ-1");
    assert_eq!(Product::find_or_fail(second.id).await?.sku, "SECOND-1");

    Ok(())
}

// --- Crafted input ------------------------------------------------------------------------

#[laravel::test]
async fn crafted_product_json_is_refused_or_ignored(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let post = |form: Value| app.post("/alpha/products").acting_as(&s.alpha_user).json(form);

    post(with(product_form("Kit", "KIT-1"), json!({ "product_type": "kit" })))
        .await
        .assert_invalid(&["product_type"]);
    post(with(product_form("Kit", "KIT-1"), json!({ "category_id": 999_999 })))
        .await
        .assert_invalid(&["category_id"]);
    post(with(
        product_form("Kit", "KIT-1"),
        json!({ "unit_category_id": 999_999 }),
    ))
    .await
    .assert_invalid(&["unit_category_id"]);
    post(with(product_form("Kit", "KIT-1"), json!({ "stock_unit_id": 999_999 })))
        .await
        .assert_invalid(&["stock_unit_id"]);
    for bad in [
        json!({ "stock_unit_id": "abc" }),
        json!({ "stock_unit_id": 1e30 }),
        json!({ "stock_unit_id": -1 }),
        json!({ "name": ["a", "b"] }),
    ] {
        let status = post(with(product_form("Kit", "KIT-1"), bad.clone()))
            .await
            .status()
            .as_u16();
        assert!((400..500).contains(&status), "{bad}: expected a 4xx, got {status}");
    }
    assert_eq!(Product::query().count().await?, 0);

    // Fields the form doesn't have are ignored: a new product is always active.
    post(with(product_form("Kit", "KIT-1"), json!({ "active": false, "id": 77 })))
        .await
        .assert_redirect();
    let kit = Product::query().filter(Product::name.eq("Kit")).first_or_fail().await?;
    assert!(kit.active);
    assert_ne!(kit.id, 77);

    // The SKU is never read: a crafted one is ignored on create and on edit.
    post(with(product_form("Crafted", "x"), json!({ "sku": { "x": 1 } })))
        .await
        .assert_redirect();
    app.put(format!("/alpha/products/{}", kit.id))
        .acting_as(&s.alpha_user)
        .json(with(product_form("Kit", "x"), json!({ "sku": { "x": 1 } })))
        .await
        .assert_redirect();
    assert_eq!(Product::find_or_fail(kit.id).await?.sku, kit.sku);

    // A unit can't be made a reference unit from the form.
    app.post("/alpha/units")
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Crate", "unit_category_id": UnitCategory::COUNT, "factor": "24", "is_reference": true }))
        .await
        .assert_redirect();
    let crate_unit = Unit::query().filter(Unit::name.eq("Crate")).first_or_fail().await?;
    assert!(!crate_unit.is_reference);

    Ok(())
}

#[laravel::test]
async fn settings_amounts_are_exact_or_refused(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let url = format!("/alpha/products/{}/settings", bolt.id);
    let put = |form: Value| app.put(&url).acting_as(&s.alpha_user).json(form);

    for (field, value) in [
        ("average_cost", json!("-0.0001")),
        ("reorder_level", json!("-1")),
        ("average_cost", json!("10000000000")),
        ("sale_price", json!("10000000000")),
        ("reorder_level", json!("100000000000")),
        ("sale_price", json!("abc")),
        ("sale_price", json!("1e3")),
        ("sale_price", json!("NaN")),
        ("purchase_unit_id", json!(999_999)),
    ] {
        put(settings_form(json!({ field: value.clone() })))
            .await
            .assert_invalid(&[field]);
    }
    assert!(CompanyProduct::for_company(s.alpha.id, bolt.id).await?.is_none());

    // The largest values that fit their columns are kept exactly.
    put(settings_form(
        json!({ "sale_price": "9999999999", "average_cost": "0.0001", "reorder_level": "99999999999" }),
    ))
    .await
    .assert_redirect();
    let row = CompanyProduct::for_company(s.alpha.id, bolt.id).await?.expect("a row");
    assert_eq!(row.sale_price, Some("9999999999".parse::<Decimal>()?));
    assert_eq!(row.average_cost, "0.0001".parse::<Decimal>()?);
    assert_eq!(row.reorder_level, Some("99999999999".parse::<Decimal>()?));

    // A JSON number is kept exactly, not through a float.
    put(settings_form(json!({ "sale_price": 0.1235 })))
        .await
        .assert_redirect();
    let row = CompanyProduct::for_company(s.alpha.id, bolt.id).await?.expect("a row");
    assert_eq!(row.sale_price, Some("0.1235".parse::<Decimal>()?));
    put(settings_form(json!({ "sale_price": 0.00001 })))
        .await
        .assert_invalid(&["sale_price"]);

    Ok(())
}

// --- Categories, units and lists ----------------------------------------------------------

#[laravel::test]
async fn deep_category_cycles_are_refused_and_the_filter_reaches_every_level(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let hardware = create!(Category::factory() { name: "Hardware" }).await?;
    let fasteners = create!(Category::factory() { name: "Fasteners", parent_id: Some(hardware.id) }).await?;
    let bolts = create!(Category::factory() { name: "Bolts", parent_id: Some(fasteners.id) }).await?;
    let metric = create!(Category::factory() { name: "Metric", parent_id: Some(bolts.id) }).await?;
    create!(Product::factory() { sku: "DEEP-1", category_id: Some(metric.id) }).await?;
    create!(Product::factory() { sku: "OTHER-1" }).await?;

    for parent in [&hardware, &metric, &bolts] {
        app.put(format!("/alpha/categories/{}", hardware.id))
            .acting_as(&s.alpha_user)
            .json(json!({ "name": "Hardware", "parent_id": parent.id }))
            .await
            .assert_invalid(&["parent_id"]);
    }
    assert_eq!(Category::find_or_fail(hardware.id).await?.parent_id, None);

    assert_eq!(
        listed(
            &app,
            &s.alpha_user,
            &format!("/alpha/products?category={}", hardware.id)
        )
        .await,
        ["DEEP-1"]
    );
    app.get(format!("/alpha/categories/{}", metric.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .equals("category.path", "Hardware / Fasteners / Bolts / Metric");

    // Moving a branch elsewhere is fine and keeps its children.
    let tools = create!(Category::factory() { name: "Tools" }).await?;
    app.put(format!("/alpha/categories/{}", bolts.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Bolts", "parent_id": tools.id }))
        .await
        .assert_redirect();
    assert_eq!(
        listed(&app, &s.alpha_user, &format!("/alpha/products?category={}", tools.id)).await,
        ["DEEP-1"]
    );

    Ok(())
}

#[laravel::test]
async fn archived_products_still_hold_their_category_and_units(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let paint = create!(Category::factory() { name: "Paint" }).await?;
    let gallon = create!(Unit::factory() {
        name: "Gallon",
        unit_category_id: UnitCategory::VOLUME,
        factor: "3.785".parse::<Decimal>()?,
    })
    .await?;
    let primer = create!(Product::factory() {
        sku: "PR-1",
        category_id: Some(paint.id),
        unit_category_id: UnitCategory::VOLUME,
        stock_unit_id: Unit::LITRE,
        purchase_unit_id: gallon.id,
    })
    .await?;
    app.post(format!("/alpha/products/{}/archive", primer.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_redirect();

    app.delete(format!("/alpha/categories/{}", paint.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_invalid(&["category"]);
    app.delete(format!("/alpha/units/{}", gallon.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_invalid(&["unit"]);
    app.put(format!("/alpha/units/{}", gallon.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Gallon", "unit_category_id": UnitCategory::VOLUME, "factor": "3.78541" }))
        .await
        .assert_invalid(&["factor"]);
    assert_eq!(Unit::find_or_fail(gallon.id).await?.factor, "3.785".parse::<Decimal>()?);

    Ok(())
}

#[laravel::test]
async fn reference_units_refuse_every_change(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    for (id, category, name) in [
        (Unit::PCS, UnitCategory::COUNT, "pcs"),
        (Unit::KG, UnitCategory::WEIGHT, "kg"),
        (Unit::LITRE, UnitCategory::VOLUME, "L"),
        (Unit::METRE, UnitCategory::LENGTH, "m"),
    ] {
        for form in [
            json!({ "name": name, "unit_category_id": category, "factor": "2" }),
            json!({ "name": format!("{name}x"), "unit_category_id": category, "factor": "1" }),
            json!({ "name": name, "unit_category_id": if category == 1 { 2 } else { 1 }, "factor": "1" }),
        ] {
            app.put(format!("/alpha/units/{id}"))
                .acting_as(&s.alpha_user)
                .json(form)
                .await
                .assert_invalid(&["unit"]);
        }
        let unit = Unit::find_or_fail(id).await?;
        assert_eq!((unit.name.as_str(), unit.unit_category_id), (name, category));
        assert_eq!(unit.factor, Decimal::from(1));
        assert!(unit.is_reference);
    }
    // The reference units were made by the migration and have no history.
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::record_type.eq("unit"))
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn bad_sort_filter_and_search_values_fall_back(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let long = "x".repeat(101);
    for url in [
        "/alpha/products?sort=price;drop%20table%20products".to_owned(),
        "/alpha/products?category=999999".to_owned(),
        "/alpha/products?category=-1&type=SERVICE&status=ALL".to_owned(),
        format!("/alpha/products?search={long}"),
        "/alpha/products?page=999999".to_owned(),
        "/alpha/categories?search=%25".to_owned(),
        format!("/alpha/categories?search={long}"),
        "/alpha/categories?page=abc".to_owned(),
        "/alpha/units?category=abc".to_owned(),
        "/alpha/units?category=999999&search=%25".to_owned(),
        format!("/alpha/units?search={long}"),
    ] {
        let status = app.get(&url).acting_as(&s.alpha_user).await.status().as_u16();
        assert_eq!(status, 200, "{url}");
    }

    // A bad sort falls back to the name order; `%` and `_` in a search are literal.
    product(&s.alpha, "Zinc washer", "ZW-1").await?;
    product(&s.alpha, "Anchor bolt", "AB_1").await?;
    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?sort=bogus").await,
        ["AB_1", "ZW-1"]
    );
    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?search=%25").await,
        Vec::<String>::new()
    );
    assert_eq!(listed(&app, &s.alpha_user, "/alpha/products?search=_").await, ["AB_1"]);

    Ok(())
}

#[laravel::test]
async fn unknown_ids_in_urls_are_not_found(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    for url in [
        "/alpha/products/999999",
        "/alpha/categories/999999",
        "/alpha/units/999999",
        "/alpha/products/abc",
    ] {
        app.get(url).acting_as(&s.alpha_user).await.assert_not_found();
    }
    app.put("/alpha/products/999999/settings")
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "sale_price": "1" })))
        .await
        .assert_not_found();
    assert_eq!(CompanyProduct::query().count().await?, 0);

    // Another company's code that doesn't exist, or one the user isn't in.
    app.get("/gamma/products")
        .acting_as(&s.alpha_user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn hidden_and_archived_products_still_open_with_their_history(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    for path in ["company-archive", "archive"] {
        app.post(format!("/alpha/products/{}/{path}", bolt.id))
            .acting_as(&s.alpha_user)
            .await
            .assert_redirect();
    }

    let history = page_history(&app, &s.alpha_user, format!("/alpha/products/{}", bolt.id)).await;
    let events: Vec<&str> = history.iter().filter_map(|entry| entry["event"].as_str()).collect();
    assert!(events.contains(&"product.archived") && events.contains(&"product.hidden"));
    // Archived wins over hidden in the list.
    app.get("/alpha/products?status=all")
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .equals("products.data.0.status", "archived");
    assert!(
        listed(&app, &s.alpha_user, "/alpha/products?status=hidden")
            .await
            .is_empty()
    );

    Ok(())
}

#[laravel::test]
async fn a_shared_price_keeps_its_currency_until_someone_changes_it(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    use_currency(&s.beta, "USD").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let priced = |price: Value| with(product_form("Hex bolt M8", "HB-M8"), json!({ "sale_price": price }));
    let save = async |user: &User, code: &str, price: Value| {
        app.put(format!("/{code}/products/{}", bolt.id))
            .acting_as(user)
            .json(priced(price))
            .await
            .assert_redirect();
        Product::find_or_fail(bolt.id).await
    };

    let saved = save(&s.alpha_user, "alpha", json!("12.50")).await?;
    assert_eq!(saved.price_currency.as_deref(), Some("PHP"));

    // Beta saving the shared details as its page shows them neither turns PHP into USD nor logs.
    let before = audit_count().await?;
    let saved = save(&s.beta_user, "beta", json!("12.5000")).await?;
    assert_eq!(saved.sale_price, Some("12.50".parse::<Decimal>()?));
    assert_eq!(saved.price_currency.as_deref(), Some("PHP"));
    assert_eq!(audit_count().await?, before);

    // A new price from Beta is in Beta's currency.
    let saved = save(&s.beta_user, "beta", json!("0.25")).await?;
    assert_eq!(saved.sale_price, Some("0.25".parse::<Decimal>()?));
    assert_eq!(saved.price_currency.as_deref(), Some("USD"));

    Ok(())
}
