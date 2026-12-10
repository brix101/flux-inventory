use crate::support::{
    TwoCompanies, assert_cannot_reach, edit_form, entries, gamma, join, manager_of, product, put_in_groups,
    save_product, set_price_here, two_companies, use_currency,
};
use app::access;
use app::models::{AuditLog, Category, Company, CompanyProduct, Product, Unit, UnitCategory, User};
use laravel::model::{create, update};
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

async fn member(s: &TwoCompanies, name: &str, email: &str, groups: &[&str]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(&s.alpha, &user).await?;
    put_in_groups(&s.alpha, &user, groups).await?;
    Ok(user)
}

async fn box_of_100() -> laravel::Result<Unit> {
    create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await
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

/// Creates a product through the form, as `user` in `company`, then gives it the form's SKU
/// through the model (the app never changes a SKU; these tests name products by it).
async fn create_product(app: &Application, user: &User, company: &str, form: Value) -> laravel::Result<Product> {
    let mut created = create_with_generated_sku(app, user, company, form.clone()).await?;
    let sku = form["sku"].as_str().expect("a sku").trim().to_owned();
    app::audit::transaction(async || update!(created { sku: sku.as_str() }).await).await?;
    Ok(created)
}

/// Creates a product through the form, as `user` in `company`, keeping its automatic SKU, and
/// checks `store` saved every other field as sent.
async fn create_with_generated_sku(
    app: &Application,
    user: &User,
    company: &str,
    form: Value,
) -> laravel::Result<Product> {
    app.post(format!("/{company}/products"))
        .acting_as(user)
        .json(form.clone())
        .await
        .assert_redirect();
    let name = form["name"].as_str().expect("a name").trim().to_owned();
    let created = Product::query()
        .filter(Product::name.eq(name))
        .order_by(Product::id.desc())
        .first_or_fail()
        .await?;
    assert_saved_as_sent(&created, &form);
    Ok(created)
}

/// The created product holds what the form sent, every field but the SKU (blank text is none).
fn assert_saved_as_sent(product: &Product, form: &Value) {
    let text = |key: &str| {
        form.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let id = |key: &str| form.get(key).and_then(Value::as_i64);
    assert_eq!(Some(product.name.clone()), text("name"));
    assert_eq!(product.barcode, text("barcode"), "barcode");
    assert_eq!(product.description, text("description"), "description");
    assert_eq!(product.category_id, id("category_id"), "category");
    assert_eq!(json!(product.product_type), form["product_type"], "type");
    assert_eq!(Some(product.unit_category_id), id("unit_category_id"), "unit category");
    assert_eq!(Some(product.stock_unit_id), id("stock_unit_id"), "stock unit");
    assert_eq!(Some(product.purchase_unit_id), id("purchase_unit_id"), "purchase unit");
    let price = text("sale_price").map(|price| price.parse::<Decimal>().expect("a price"));
    assert_eq!(product.sale_price, price, "sale price");
    assert_eq!(product.price_currency.is_some(), price.is_some(), "price currency");
}

fn settings_form(changes: Value) -> Value {
    with(
        json!({
            "average_cost": null,
            "sale_price": null,
            "reorder_level": null,
            "purchase_unit_id": null,
        }),
        changes,
    )
}

fn skus(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|row| row["sku"].as_str().unwrap_or_default().to_owned())
        .collect()
}

async fn listed(app: &Application, user: &User, url: &str) -> Vec<String> {
    let mut found = Vec::new();
    app.get(url)
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("products/Index")
        .satisfies("products.data", |rows: Vec<Value>| {
            found = skus(&rows);
            true
        });
    found
}

async fn settings_of(company_id: i64, product: &Product) -> laravel::Result<Option<CompanyProduct>> {
    CompanyProduct::for_company(company_id, product.id).await
}

// --- Shared catalog -----------------------------------------------------------------------

#[laravel::test]
async fn a_product_created_in_alpha_shows_in_beta_and_opens_with_no_settings_row(
    app: Application,
) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    assert_eq!(bolt.unit_category_id, UnitCategory::COUNT);

    assert_eq!(listed(&app, &s.beta_user, "/beta/products").await, ["HB-M8"]);

    app.get(format!("/beta/products/{}", bolt.id))
        .acting_as(&s.beta_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("products/Form")
        .equals("product.name", "Hex bolt M8")
        .equals("product.sku", "HB-M8")
        .equals("settings.active", true)
        .equals("settings.averageCost", "0.0000")
        .equals("settings.salePrice", Value::Null)
        .equals("settings.purchaseUnitId", Value::Null)
        .equals("can.editCatalog", true);
    assert!(settings_of(s.beta.id, &bolt).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn creating_a_product_goes_to_its_page_and_the_sku_never_changes(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-01T00:00:00Z".parse::<laravel::time::Timestamp>()?);
    let s = managers().await?;

    let response = app
        .post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(product_form("Hex bolt M8", "  HB-M8  "))
        .await;
    let bolt = Product::query()
        .filter(Product::name.eq("Hex bolt M8"))
        .first_or_fail()
        .await?;
    response.assert_redirect_to(format!("/alpha/products/{}", bolt.id));
    assert_eq!(bolt.sku, "P2600001", "a new product gets the next automatic SKU");
    assert!(bolt.barcode.is_none());

    // The SKU is read-only: one sent with an update is ignored.
    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .json(product_form("Hex bolt M8", "  HB-M8  "))
        .await
        .assert_redirect();
    assert_eq!(Product::find_or_fail(bolt.id).await?.sku, "P2600001");

    app.get("/alpha/products/create")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("products/Form")
        .equals("product", Value::Null);

    Ok(())
}

#[laravel::test]
async fn a_duplicate_barcode_is_refused_and_an_update_never_takes_a_sku(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(product_form("Hex bolt M8", "HB-M8"), json!({ "barcode": "4800123" })),
    )
    .await?;
    let nut = create_product(&app, &s.alpha_user, "alpha", product_form("Hex nut M8", "HN-M8")).await?;

    // Another product's SKU sent with an update is ignored, not refused.
    app.put(format!("/alpha/products/{}", nut.id))
        .acting_as(&s.alpha_user)
        .json(product_form("Hex nut M8", "hb-m8"))
        .await
        .assert_redirect();
    assert_eq!(Product::find_or_fail(nut.id).await?.sku, "HN-M8");

    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(with(
            product_form("Bolt copy", "HB-COPY"),
            json!({ "barcode": "4800123" }),
        ))
        .await
        .assert_invalid_messages(&[("barcode", "Already used by Hex bolt M8")]);

    // An archived product still holds its barcode, against an edit from another company too.
    app.post(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    app.put(format!("/beta/products/{}", nut.id))
        .acting_as(&s.beta_user)
        .json(with(
            product_form("Hex nut M8", "HN-M8"),
            json!({ "barcode": "4800123" }),
        ))
        .await
        .assert_invalid_messages(&[("barcode", "Already used by Hex bolt M8 (archived)")]);
    app.put(format!("/alpha/products/{}", nut.id))
        .acting_as(&s.alpha_user)
        .json(product_form("Hex nut M8 (zinc)", "hn-m8"))
        .await
        .assert_redirect();
    let nut = Product::find_or_fail(nut.id).await?;
    assert_eq!((nut.name.as_str(), nut.sku.as_str()), ("Hex nut M8 (zinc)", "HN-M8"));

    // Barcodes are letters and digits only.
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(with(product_form("Washer", "WS-8"), json!({ "barcode": "48-00 1" })))
        .await
        .assert_invalid(&["barcode"]);
    assert_eq!(Product::query().count().await?, 2);

    Ok(())
}

#[laravel::test]
async fn a_unit_from_another_category_is_refused(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let pack = box_of_100().await?;

    // kg for a product counted in pcs: as the stock unit and as the purchase unit.
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(with(
            product_form("Hex bolt M8", "HB-M8"),
            json!({ "stock_unit_id": Unit::KG }),
        ))
        .await
        .assert_invalid(&["stock_unit_id"]);
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(with(
            product_form("Hex bolt M8", "HB-M8"),
            json!({ "purchase_unit_id": Unit::KG }),
        ))
        .await
        .assert_invalid(&["purchase_unit_id"]);

    let bolt = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(
            product_form("Hex bolt M8", "HB-M8"),
            json!({ "purchase_unit_id": pack.id }),
        ),
    )
    .await?;
    assert_eq!(bolt.purchase_unit_id, pack.id);

    // The stock unit may change within the category, but the category itself is fixed.
    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .json(with(
            product_form("Hex bolt M8", "HB-M8"),
            json!({ "stock_unit_id": Unit::KG }),
        ))
        .await
        .assert_invalid(&["stock_unit_id"]);
    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .json(with(
            product_form("Hex bolt M8", "HB-M8"),
            json!({ "unit_category_id": UnitCategory::WEIGHT, "stock_unit_id": Unit::KG, "purchase_unit_id": Unit::KG }),
        ))
        .await
        .assert_invalid(&["unit_category_id"]);
    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .json(with(
            product_form("Hex bolt M8", "HB-M8"),
            json!({ "stock_unit_id": pack.id }),
        ))
        .await
        .assert_redirect();
    assert_eq!(Product::find_or_fail(bolt.id).await?.stock_unit_id, pack.id);

    // And a company's own purchase unit.
    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "purchase_unit_id": Unit::KG })))
        .await
        .assert_invalid(&["purchase_unit_id"]);
    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "purchase_unit_id": Unit::PCS })))
        .await
        .assert_redirect();
    let settings = settings_of(s.alpha.id, &bolt).await?.expect("a settings row");
    assert_eq!(settings.purchase_unit_id, Some(Unit::PCS));

    Ok(())
}

#[laravel::test]
async fn a_service_product_refuses_a_reorder_level(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let delivery = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(
            product_form("Delivery", "SRV-DEL"),
            json!({ "product_type": "service" }),
        ),
    )
    .await?;

    app.put(format!("/alpha/products/{}/settings", delivery.id))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "reorder_level": "5.000" })))
        .await
        .assert_invalid(&["reorder_level"]);
    assert!(settings_of(s.alpha.id, &delivery).await?.is_none());

    app.put(format!("/alpha/products/{}/settings", delivery.id))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "sale_price": "350.00" })))
        .await
        .assert_redirect();

    Ok(())
}

// --- Per-company settings -----------------------------------------------------------------

#[laravel::test]
async fn a_price_set_in_alpha_does_not_change_betas(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;

    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&s.alpha_user)
        .json(settings_form(
            json!({ "sale_price": "12.50", "average_cost": "8.25", "reorder_level": "20" }),
        ))
        .await
        .assert_redirect();
    app.put(format!("/beta/products/{}/settings", bolt.id))
        .acting_as(&s.beta_user)
        .json(settings_form(json!({ "sale_price": "13" })))
        .await
        .assert_redirect();

    app.get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .equals("settings.salePrice", "12.5000")
        .equals("settings.averageCost", "8.2500")
        .equals("settings.reorderLevel", "20.000");
    app.get(format!("/beta/products/{}", bolt.id))
        .acting_as(&s.beta_user)
        .await
        .assert_inertia()
        .equals("settings.salePrice", "13.0000")
        .equals("settings.averageCost", "0.0000")
        .equals("settings.reorderLevel", Value::Null);
    app.get("/beta/products")
        .acting_as(&s.beta_user)
        .await
        .assert_inertia()
        .equals("products.data.0.salePrice", "13.0000");

    Ok(())
}

#[laravel::test]
async fn prices_keep_four_decimals_exactly_and_refuse_more(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    let url = format!("/alpha/products/{}/settings", bolt.id);

    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "sale_price": "0.1235" })))
        .await
        .assert_redirect();
    let settings = settings_of(s.alpha.id, &bolt).await?.expect("a settings row");
    assert_eq!(settings.sale_price, Some("0.1235".parse::<Decimal>()?));

    for (field, value) in [
        ("sale_price", "1.23456"),
        ("average_cost", "1.23456"),
        ("reorder_level", "1.2345"),
        ("sale_price", "-1"),
        ("sale_price", "100000000000"),
    ] {
        app.put(&url)
            .acting_as(&s.alpha_user)
            .json(settings_form(json!({ field: value })))
            .await
            .assert_invalid(&[field]);
    }
    let settings = settings_of(s.alpha.id, &bolt).await?.expect("a settings row");
    assert_eq!(settings.sale_price, Some("0.1235".parse::<Decimal>()?));

    Ok(())
}

// --- Archive and hide ---------------------------------------------------------------------

#[laravel::test]
async fn hiding_in_alpha_leaves_beta_alone_and_archiving_hides_everywhere(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    create_product(&app, &s.alpha_user, "alpha", product_form("Hex nut M8", "HN-M8")).await?;

    app.post(format!("/alpha/products/{}/company-archive", bolt.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!settings_of(s.alpha.id, &bolt).await?.expect("a settings row").active);

    assert_eq!(listed(&app, &s.alpha_user, "/alpha/products").await, ["HN-M8"]);
    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?status=hidden").await,
        ["HB-M8"]
    );
    assert_eq!(listed(&app, &s.beta_user, "/beta/products").await, ["HB-M8", "HN-M8"]);
    assert!(
        listed(&app, &s.beta_user, "/beta/products?status=hidden")
            .await
            .is_empty()
    );

    // A hidden product still opens, with its history.
    app.get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("settings.active", false);

    app.delete(format!("/alpha/products/{}/company-archive", bolt.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_redirect();
    assert_eq!(listed(&app, &s.alpha_user, "/alpha/products").await, ["HB-M8", "HN-M8"]);

    app.post(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!Product::find_or_fail(bolt.id).await?.active);
    assert_eq!(listed(&app, &s.alpha_user, "/alpha/products").await, ["HN-M8"]);
    assert_eq!(listed(&app, &s.beta_user, "/beta/products").await, ["HN-M8"]);
    assert_eq!(
        listed(&app, &s.beta_user, "/beta/products?status=archived").await,
        ["HB-M8"]
    );
    assert_eq!(
        listed(&app, &s.beta_user, "/beta/products?status=all").await,
        ["HB-M8", "HN-M8"]
    );
    app.get(format!("/beta/products/{}", bolt.id))
        .acting_as(&s.beta_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("product.active", false);

    app.delete(format!("/beta/products/{}/archive", bolt.id))
        .acting_as(&s.beta_user)
        .await
        .assert_redirect();
    assert!(Product::find_or_fail(bolt.id).await?.active);

    Ok(())
}

#[laravel::test]
async fn archiving_hiding_and_pricing_write_history(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_with_generated_sku(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;

    app.post(format!("/alpha/products/{}/company-archive", bolt.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    app.post(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();

    let events = |record_type: &'static str| async move {
        AuditLog::query()
            .filter(AuditLog::record_type.eq(record_type) & AuditLog::subject_id.eq(bolt.id))
            .order_by(AuditLog::id)
            .pluck(AuditLog::event)
            .await
    };
    assert_eq!(events("product").await?, ["created", "product.archived"]);
    assert_eq!(events("product_settings").await?, ["product.hidden"]);
    let settings_logs = AuditLog::query()
        .filter(AuditLog::record_type.eq("product_settings"))
        .pluck(AuditLog::company_id)
        .await?;
    assert_eq!(settings_logs, [Some(s.alpha.id)]);

    Ok(())
}

// --- List ---------------------------------------------------------------------------------

#[laravel::test]
async fn the_list_searches_filters_and_sorts(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let hardware = create!(Category::factory() { name: "Hardware" }).await?;
    let fasteners = create!(Category::factory() { name: "Fasteners", parent_id: Some(hardware.id) }).await?;
    let paint = create!(Category::factory() { name: "Paint" }).await?;

    let bolt = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(
            product_form("Hex bolt M8", "HB-M8"),
            json!({ "category_id": fasteners.id, "barcode": "4800123" }),
        ),
    )
    .await?;
    let hammer = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(
            product_form("Claw hammer", "HM-16"),
            json!({ "category_id": hardware.id }),
        ),
    )
    .await?;
    create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(product_form("Primer", "PR-1"), json!({ "category_id": paint.id })),
    )
    .await?;
    create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(
            product_form("Delivery", "SRV-DEL"),
            json!({ "product_type": "service" }),
        ),
    )
    .await?;

    for (product, price) in [(&bolt, "12.50"), (&hammer, "4.00")] {
        app.put(format!("/alpha/products/{}/settings", product.id))
            .acting_as(&s.alpha_user)
            .json(settings_form(json!({ "sale_price": price })))
            .await
            .assert_redirect();
    }

    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?search=hex").await,
        ["HB-M8"]
    );
    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?search=hm-1").await,
        ["HM-16"]
    );
    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?search=480012").await,
        ["HB-M8"]
    );
    // The category filter includes its subcategories.
    assert_eq!(
        listed(
            &app,
            &s.alpha_user,
            &format!("/alpha/products?category={}", hardware.id)
        )
        .await,
        ["HM-16", "HB-M8"]
    );
    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?type=service").await,
        ["SRV-DEL"]
    );
    // Empty prices sort last both ways.
    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?sort=price").await[..2],
        ["HM-16", "HB-M8"]
    );
    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?sort=-price").await[..2],
        ["HB-M8", "HM-16"]
    );
    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?sort=-sku").await,
        ["SRV-DEL", "PR-1", "HM-16", "HB-M8"]
    );

    app.get(format!("/alpha/products?category={}", fasteners.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .equals("products.data.0.categoryPath", "Hardware / Fasteners")
        .equals("products.data.0.stockUnit", "pcs")
        .equals("products.data.0.status", "active")
        .equals("filters.category", fasteners.id);

    // Bad values fall back instead of failing the page.
    for url in [
        "/alpha/products?sort=bogus",
        "/alpha/products?status=nope&type=nope",
        "/alpha/products?category=abc&page=-1",
    ] {
        app.get(url)
            .acting_as(&s.alpha_user)
            .await
            .assert_ok()
            .assert_inertia()
            .component("products/Index");
    }

    Ok(())
}

#[laravel::test]
async fn the_list_pages_by_fifty_with_relative_links(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    for n in 0..51 {
        create!(Product::factory() { sku: format!("SKU-{n:03}") }).await?;
    }

    let mut next = String::new();
    app.get("/alpha/products?sort=sku&search=sku")
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .has_count("products.data", 50)
        .satisfies("products.next_page_url", |url: String| {
            next = url;
            true
        });
    assert!(
        next.starts_with("/alpha/products?"),
        "expected a relative URL, got {next}"
    );
    assert!(next.contains("sort=sku") && next.contains("search=sku"));
    assert_eq!(listed(&app, &s.alpha_user, &next).await, ["SKU-050"]);

    Ok(())
}

// --- Permissions and isolation ------------------------------------------------------------

#[laravel::test]
async fn each_action_needs_its_permission(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    let viewer = member(&s, "Vic Viewer", "vic@flux.test", &["inventory_user"]).await?;

    app.get("/alpha/products").acting_as(&viewer).await.assert_ok();
    app.get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&viewer)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("can.create", false)
        .equals("can.editCatalog", false)
        .equals("can.editSettings", false)
        .equals("can.hide", false);

    // Without products:create, catalog:edit, products:edit or products:delete.
    app.get("/alpha/products/create")
        .acting_as(&viewer)
        .await
        .assert_forbidden();
    app.post("/alpha/products")
        .acting_as(&viewer)
        .json(product_form("Hex nut M8", "HN-M8"))
        .await
        .assert_forbidden();
    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&viewer)
        .json(product_form("Renamed", "HB-M8"))
        .await
        .assert_forbidden();
    app.post(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&viewer)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.delete(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&viewer)
        .await
        .assert_forbidden();
    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&viewer)
        .json(settings_form(json!({ "sale_price": "1.00" })))
        .await
        .assert_forbidden();
    app.post(format!("/alpha/products/{}/company-archive", bolt.id))
        .acting_as(&viewer)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.delete(format!("/alpha/products/{}/company-archive", bolt.id))
        .acting_as(&viewer)
        .await
        .assert_forbidden();

    let bolt = Product::find_or_fail(bolt.id).await?;
    assert_eq!(bolt.name, "Hex bolt M8");
    assert!(bolt.active);
    assert!(settings_of(s.alpha.id, &bolt).await?.is_none());

    // Without products:view, not even the list.
    let outsider = member(&s, "Sal Sales", "sal@flux.test", &["settings_admin"]).await?;
    app.get("/alpha/products").acting_as(&outsider).await.assert_forbidden();
    app.get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&outsider)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn catalog_edit_alone_does_not_set_prices(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    let editor = member(&s, "Cat Editor", "cat@flux.test", &["inventory_user"]).await?;
    app.put(format!("/alpha/settings/users/{}/overrides", editor.id))
        .acting_as(
            &member(
                &s,
                "Ada Admin",
                "ada@flux.test",
                &["settings_admin", "inventory_manager"],
            )
            .await?,
        )
        .json(json!({ "granted": ["catalog:edit"], "denied": [] }))
        .await
        .assert_redirect();

    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&editor)
        .json(product_form("Hex bolt M8 zinc", "HB-M8"))
        .await
        .assert_redirect();
    assert_eq!(Product::find_or_fail(bolt.id).await?.name, "Hex bolt M8 zinc");
    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&editor)
        .json(settings_form(json!({ "sale_price": "1.00" })))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_cannot_reach_betas_product_pages(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;

    app.get(format!("/beta/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    app.put(format!("/beta/products/{}/settings", bolt.id))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "sale_price": "1.00" })))
        .await
        .assert_forbidden();
    for url in ["/beta/products".to_owned(), "/beta/products/create".to_owned()] {
        assert_cannot_reach(&app, &s.alpha_user, &url).await;
    }
    for path in ["archive", "company-archive"] {
        app.post(format!("/beta/products/{}/{path}", bolt.id))
            .acting_as(&s.alpha_user)
            .json(json!({}))
            .await
            .assert_forbidden();
    }
    assert!(settings_of(s.beta.id, &bolt).await?.is_none());
    assert!(Product::find_or_fail(bolt.id).await?.active);

    // Beta's settings never show on Alpha's page.
    app.put(format!("/beta/products/{}/settings", bolt.id))
        .acting_as(&s.beta_user)
        .json(settings_form(json!({ "sale_price": "99.00" })))
        .await
        .assert_redirect();
    app.get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .equals("settings.salePrice", Value::Null);

    Ok(())
}

#[laravel::test]
async fn settings_errors_are_kept_apart_from_the_product_forms(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    let page = format!("/alpha/products/{}", bolt.id);

    // Both forms have a purchase unit, so the settings form's errors go under `settings`.
    app.put(format!("{page}/settings"))
        .acting_as(&s.alpha_user)
        .from(&page)
        .form([("sale_price", "1.23456"), ("purchase_unit_id", &Unit::KG.to_string())])
        .await
        .assert_invalid_in("settings", &["sale_price"]);
    app.put(format!("{page}/settings"))
        .acting_as(&s.alpha_user)
        .from(&page)
        .form([("purchase_unit_id", &Unit::KG.to_string())])
        .await
        .assert_invalid_in("settings", &["purchase_unit_id"]);

    Ok(())
}

#[laravel::test]
async fn unit_and_code_errors_come_back_together(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(product_form("Hex bolt M8", "HB-M8"), json!({ "barcode": "4800123" })),
    )
    .await?;
    let nut = create_product(&app, &s.alpha_user, "alpha", product_form("Hex nut M8", "HN-M8")).await?;

    // The SKU is never read (automatic on create, read-only after), so only the barcode and units
    // can clash.
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(with(
            product_form("Bolt copy", "hb-m8"),
            json!({ "barcode": "4800123", "stock_unit_id": Unit::KG }),
        ))
        .await
        .assert_invalid(&["barcode", "stock_unit_id"]);
    app.put(format!("/alpha/products/{}", nut.id))
        .acting_as(&s.alpha_user)
        .json(with(
            product_form("Hex nut M8", "hb-m8"),
            json!({ "barcode": "4800123", "stock_unit_id": Unit::KG }),
        ))
        .await
        .assert_invalid(&["barcode", "stock_unit_id"]);

    app.put(format!("/alpha/products/{}", nut.id))
        .acting_as(&s.alpha_user)
        .json(with(
            product_form("Hex nut M8", "HB-M8"),
            json!({ "unit_category_id": UnitCategory::WEIGHT, "purchase_unit_id": Unit::PCS }),
        ))
        .await
        .assert_invalid(&["unit_category_id", "purchase_unit_id"]);
    assert_eq!(Product::find_or_fail(nut.id).await?.sku, "HN-M8");
    assert_eq!(Product::find_or_fail(bolt.id).await?.sku, "HB-M8");

    Ok(())
}

#[laravel::test]
async fn the_first_settings_save_copies_the_products_unit_category(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let cement = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(
            product_form("Portland cement", "CEM-40"),
            json!({ "unit_category_id": UnitCategory::WEIGHT, "stock_unit_id": Unit::KG, "purchase_unit_id": Unit::KG }),
        ),
    )
    .await?;

    app.put(format!("/alpha/products/{}/settings", cement.id))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "purchase_unit_id": Unit::KG })))
        .await
        .assert_redirect();
    let row = settings_of(s.alpha.id, &cement).await?.expect("a settings row");
    assert_eq!(row.unit_category_id, UnitCategory::WEIGHT);

    // Hiding in another company creates that company's row the same way, once.
    for _ in 0..2 {
        app.post(format!("/beta/products/{}/company-archive", cement.id))
            .acting_as(&s.beta_user)
            .json(json!({}))
            .await
            .assert_redirect();
    }
    let beta_rows = CompanyProduct::query()
        .filter(CompanyProduct::company_id.eq(s.beta.id))
        .get()
        .await?;
    assert_eq!(beta_rows.len(), 1);
    assert_eq!(beta_rows[0].unit_category_id, UnitCategory::WEIGHT);
    assert!(!beta_rows[0].active);

    Ok(())
}

/// The product page's History field names, per entry, loaded the way the page loads them.
async fn history_fields(app: &Application, user: &User, url: &str) -> Vec<(String, Vec<String>)> {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    let page = page.load_deferred_props().await;
    page.prop("history")
        .and_then(Value::as_array)
        .expect("a history list")
        .iter()
        .map(|entry| {
            let fields = entry["changes"]
                .as_array()
                .expect("changes")
                .iter()
                .map(|change| change["field"].as_str().unwrap_or_default().to_owned())
                .collect();
            (entry["recordType"].as_str().unwrap_or_default().to_owned(), fields)
        })
        .collect()
}

#[laravel::test]
async fn only_people_who_edit_settings_see_the_average_cost(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    let url = format!("/alpha/products/{}", bolt.id);
    let settings_url = format!("/alpha/products/{}/settings", bolt.id);
    // One save with both, one with only the cost.
    app.put(&settings_url)
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "average_cost": "8.5", "sale_price": "12" })))
        .await
        .assert_redirect();
    app.put(&settings_url)
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "average_cost": "9", "sale_price": "12" })))
        .await
        .assert_redirect();

    app.get(&url)
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("settings.averageCost", "9.0000")
        .equals("settings.salePrice", "12.0000");
    let manager_history = history_fields(&app, &s.alpha_user, &url).await;
    let settings_entries: Vec<_> = manager_history
        .iter()
        .filter(|(record_type, _)| record_type == "product_settings")
        .collect();
    assert_eq!(settings_entries.len(), 2);
    assert!(
        settings_entries
            .iter()
            .all(|(_, fields)| fields.contains(&"Average cost".to_owned()))
    );

    for groups in [&["viewer"][..], &["sales_manager"][..]] {
        let email = format!("{}@cost.test", groups[0]);
        let reader = member(&s, "Rae Reader", &email, groups).await?;
        app.get(&url)
            .acting_as(&reader)
            .await
            .assert_ok()
            .assert_inertia()
            .missing("settings.averageCost")
            .equals("settings.salePrice", "12.0000");

        let history = history_fields(&app, &reader, &url).await;
        assert!(
            history
                .iter()
                .all(|(_, fields)| !fields.contains(&"Average cost".to_owned())),
            "{groups:?} saw the average cost in {history:?}"
        );
        let settings_entries: Vec<_> = history
            .iter()
            .filter(|(record_type, _)| record_type == "product_settings")
            .collect();
        // The cost-only save leaves nothing to show; the first still shows the price.
        assert_eq!(settings_entries.len(), 1, "{groups:?}: {history:?}");
        assert_eq!(settings_entries[0].1, vec!["Sale price here".to_owned()]);
    }

    Ok(())
}

// --- Owner and shared price ---------------------------------------------------------------

/// The price used here and where it comes from, per SKU, in list order.
async fn listed_prices(app: &Application, user: &User, url: &str) -> Vec<(String, Value, Value)> {
    let mut found = Vec::new();
    app.get(url)
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("products.data", |rows: Vec<Value>| {
            found = rows
                .iter()
                .map(|row| {
                    (
                        row["sku"].as_str().unwrap_or_default().to_owned(),
                        row["salePrice"].clone(),
                        row["priceSource"].clone(),
                    )
                })
                .collect();
            true
        });
    found
}

/// Saves the shared details with this shared price, as `user` in `company`.
async fn set_shared_price(app: &Application, user: &User, company: &str, product: &Product, price: Value) {
    app.put(format!("/{company}/products/{}", product.id))
        .acting_as(user)
        .json(with(
            product_form(&product.name, &product.sku),
            json!({ "sale_price": price }),
        ))
        .await
        .assert_redirect();
}

#[laravel::test]
async fn a_product_created_in_beta_is_owned_by_beta_and_alpha_can_rename_it(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.beta_user, "beta", product_form("Hex bolt M8", "HB-M8")).await?;
    assert_eq!(bolt.owner_company_id, s.beta.id);

    app.get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("product.ownerCompany", json!({ "id": s.beta.id, "name": "Beta" }))
        .equals("can.editCatalog", true)
        .equals("can.changeOwner", false);

    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .json(product_form("Hex bolt M8 zinc", "HB-M8"))
        .await
        .assert_redirect();
    let bolt = Product::find_or_fail(bolt.id).await?;
    assert_eq!(bolt.name, "Hex bolt M8 zinc");
    assert_eq!(bolt.owner_company_id, s.beta.id);

    Ok(())
}

#[laravel::test]
async fn only_a_super_admin_changes_the_owner(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    let url = format!("/alpha/products/{}", bolt.id);
    let moved_to = |owner: Value| {
        with(
            product_form("Hex bolt M8", "HB-M8"),
            json!({ "owner_company_id": owner }),
        )
    };

    // Ignored from anyone else, even an id that doesn't exist.
    for owner in [json!(s.beta.id), json!(999_999)] {
        app.put(&url)
            .acting_as(&s.alpha_user)
            .json(moved_to(owner))
            .await
            .assert_redirect();
        assert_eq!(Product::find_or_fail(bolt.id).await?.owner_company_id, s.alpha.id);
    }

    let admin = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;
    app.get(&url)
        .acting_as(&admin)
        .await
        .assert_inertia()
        .equals("can.changeOwner", true);
    app.put(&url)
        .acting_as(&admin)
        .json(moved_to(json!(999_999)))
        .await
        .assert_invalid(&["owner_company_id"]);
    assert_eq!(Product::find_or_fail(bolt.id).await?.owner_company_id, s.alpha.id);
    app.put(&url)
        .acting_as(&admin)
        .json(moved_to(json!(s.beta.id)))
        .await
        .assert_redirect();
    assert_eq!(Product::find_or_fail(bolt.id).await?.owner_company_id, s.beta.id);

    // Leaving the field out keeps the owner.
    app.put(&url)
        .acting_as(&admin)
        .json(product_form("Hex bolt M8", "HB-M8"))
        .await
        .assert_redirect();
    assert_eq!(Product::find_or_fail(bolt.id).await?.owner_company_id, s.beta.id);

    Ok(())
}

#[laravel::test]
async fn a_shared_price_shows_in_beta_until_beta_sets_its_own(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    set_shared_price(&app, &s.alpha_user, "alpha", &bolt, json!("12.50")).await;

    let saved = Product::find_or_fail(bolt.id).await?;
    assert_eq!(saved.sale_price, Some("12.50".parse::<Decimal>()?));
    assert_eq!(saved.price_currency.as_deref(), Some("PHP"));
    let shared = || vec![("HB-M8".to_owned(), json!("12.5000"), json!("shared"))];
    assert_eq!(listed_prices(&app, &s.beta_user, "/beta/products").await, shared());
    app.get(format!("/beta/products/{}", bolt.id))
        .acting_as(&s.beta_user)
        .await
        .assert_inertia()
        .equals("product.salePrice", "12.5000")
        .equals("product.priceCurrency", "PHP")
        .equals("settings.salePrice", Value::Null);

    // Beta's own price wins in Beta only.
    let beta_settings = format!("/beta/products/{}/settings", bolt.id);
    app.put(&beta_settings)
        .acting_as(&s.beta_user)
        .json(settings_form(json!({ "sale_price": "13" })))
        .await
        .assert_redirect();
    assert_eq!(
        listed_prices(&app, &s.beta_user, "/beta/products").await,
        [("HB-M8".to_owned(), json!("13.0000"), json!("company"))]
    );
    assert_eq!(listed_prices(&app, &s.alpha_user, "/alpha/products").await, shared());
    assert_eq!(
        Product::find_or_fail(bolt.id).await?.sale_price,
        Some("12.50".parse::<Decimal>()?)
    );

    // Clearing it falls back to the shared price.
    app.put(&beta_settings)
        .acting_as(&s.beta_user)
        .json(settings_form(json!({})))
        .await
        .assert_redirect();
    assert_eq!(listed_prices(&app, &s.beta_user, "/beta/products").await, shared());

    Ok(())
}

#[laravel::test]
async fn a_company_in_another_currency_gets_no_price_from_the_shared_one(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    use_currency(&s.beta, "USD").await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    set_shared_price(&app, &s.alpha_user, "alpha", &bolt, json!("12.50")).await;

    assert_eq!(
        listed_prices(&app, &s.beta_user, "/beta/products").await,
        [("HB-M8".to_owned(), Value::Null, Value::Null)]
    );
    app.get(format!("/beta/products/{}", bolt.id))
        .acting_as(&s.beta_user)
        .await
        .assert_inertia()
        .equals("product.salePrice", "12.5000")
        .equals("product.priceCurrency", "PHP");

    // Beta's own price is used, in Beta's currency, never converted.
    app.put(format!("/beta/products/{}/settings", bolt.id))
        .acting_as(&s.beta_user)
        .json(settings_form(json!({ "sale_price": "0.25" })))
        .await
        .assert_redirect();
    assert_eq!(
        listed_prices(&app, &s.beta_user, "/beta/products").await,
        [("HB-M8".to_owned(), json!("0.2500"), json!("company"))]
    );

    Ok(())
}

#[laravel::test]
async fn a_shared_price_keeps_four_decimals_exactly_and_refuses_more(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let created = create_with_generated_sku(
        &app,
        &s.alpha_user,
        "alpha",
        with(product_form("Hex bolt M8", "HB-M8"), json!({ "sale_price": "0.1235" })),
    )
    .await?;
    assert_eq!(created.sale_price, Some("0.1235".parse::<Decimal>()?));
    assert_eq!(created.price_currency.as_deref(), Some("PHP"));
    assert_eq!(created.owner_company_id, s.alpha.id);

    for bad in [json!("1.23456"), json!("-1"), json!("10000000000"), json!("abc")] {
        app.put(format!("/alpha/products/{}", created.id))
            .acting_as(&s.alpha_user)
            .json(with(product_form("Hex bolt M8", "HB-M8"), json!({ "sale_price": bad })))
            .await
            .assert_invalid(&["sale_price"]);
    }
    let kept = Product::find_or_fail(created.id).await?;
    assert_eq!(kept.sale_price, Some("0.1235".parse::<Decimal>()?));

    // Clearing the price clears its currency too.
    set_shared_price(&app, &s.alpha_user, "alpha", &kept, Value::Null).await;
    let cleared = Product::find_or_fail(created.id).await?;
    assert_eq!(cleared.sale_price, None);
    assert_eq!(cleared.price_currency, None);

    Ok(())
}

#[laravel::test]
async fn the_list_sorts_by_the_price_used_here_with_empty_last(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let cheap = create_product(&app, &s.alpha_user, "alpha", product_form("Anchor", "AN-1")).await?;
    let dear = create_product(&app, &s.alpha_user, "alpha", product_form("Bracket", "BR-1")).await?;
    create_product(&app, &s.alpha_user, "alpha", product_form("Clamp", "CL-1")).await?;
    set_shared_price(&app, &s.alpha_user, "alpha", &cheap, json!("5")).await;
    set_shared_price(&app, &s.alpha_user, "alpha", &dear, json!("20")).await;
    app.put(format!("/beta/products/{}/settings", dear.id))
        .acting_as(&s.beta_user)
        .json(settings_form(json!({ "sale_price": "1" })))
        .await
        .assert_redirect();

    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?sort=price").await,
        ["AN-1", "BR-1", "CL-1"]
    );
    assert_eq!(
        listed(&app, &s.alpha_user, "/alpha/products?sort=-price").await,
        ["BR-1", "AN-1", "CL-1"]
    );
    assert_eq!(
        listed(&app, &s.beta_user, "/beta/products?sort=price").await,
        ["BR-1", "AN-1", "CL-1"]
    );
    assert_eq!(
        listed(&app, &s.beta_user, "/beta/products?sort=-price").await,
        ["AN-1", "BR-1", "CL-1"]
    );

    // A shared price in another currency counts as no price.
    use_currency(&s.beta, "USD").await?;
    assert_eq!(
        listed(&app, &s.beta_user, "/beta/products?sort=-price").await,
        ["BR-1", "AN-1", "CL-1"]
    );
    assert_eq!(
        listed(&app, &s.beta_user, "/beta/products?sort=price").await,
        ["BR-1", "AN-1", "CL-1"]
    );

    Ok(())
}

#[laravel::test]
async fn used_by_lists_the_other_companies_with_settings_only(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", product_form("Hex bolt M8", "HB-M8")).await?;
    let used_by = async |user: &User, company: &str| {
        let mut found = Value::Null;
        app.get(format!("/{company}/products/{}", bolt.id))
            .acting_as(user)
            .await
            .assert_ok()
            .assert_inertia()
            .satisfies("product.usedBy", |value: Value| {
                found = value;
                true
            });
        found
    };

    assert_eq!(used_by(&s.alpha_user, "alpha").await, json!([]));

    // Alpha's own settings never list Alpha.
    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "sale_price": "12" })))
        .await
        .assert_redirect();
    assert_eq!(used_by(&s.alpha_user, "alpha").await, json!([]));
    assert_eq!(
        used_by(&s.beta_user, "beta").await,
        json!([{ "id": s.alpha.id, "name": "Alpha" }])
    );

    // Hide here counts as using it too.
    app.post(format!("/beta/products/{}/company-archive", bolt.id))
        .acting_as(&s.beta_user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(
        used_by(&s.alpha_user, "alpha").await,
        json!([{ "id": s.beta.id, "name": "Beta" }])
    );

    Ok(())
}

fn row(sku: &str, price: Option<&str>, source: Option<&str>) -> (String, Value, Value) {
    (sku.to_owned(), json!(price), json!(source))
}

async fn super_admin() -> laravel::Result<User> {
    create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await
}

/// The product routes skip scoped bindings, so membership is the only guard: an Alpha-only user
/// with every catalog permission in Alpha reaches nothing through Beta's URLs, whoever owns the
/// product, and nothing changes or gets logged.
#[laravel::test]
async fn an_alpha_only_user_reaches_no_beta_product_url_for_any_owner(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let gamma = gamma().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager", access::ADMINISTRATOR]).await?;
    let products = [
        product(&s.alpha, "Alpha bolt", "AB-1").await?,
        product(&s.beta, "Beta bolt", "BB-1").await?,
        product(&gamma, "Gamma bolt", "GB-1").await?,
    ];
    let audit_before = AuditLog::query().count().await?;

    for bolt in &products {
        let base = format!("/beta/products/{}", bolt.id);
        app.get(&base).acting_as(&s.alpha_user).await.assert_forbidden();
        app.put(&base)
            .acting_as(&s.alpha_user)
            .json(edit_form(
                bolt,
                json!({ "name": "Hijacked", "sale_price": "1", "owner_company_id": s.alpha.id }),
            ))
            .await
            .assert_forbidden();
        app.put(format!("{base}/settings"))
            .acting_as(&s.alpha_user)
            .json(json!({ "sale_price": "1", "average_cost": "1" }))
            .await
            .assert_forbidden();
        for path in ["archive", "company-archive"] {
            app.post(format!("{base}/{path}"))
                .acting_as(&s.alpha_user)
                .json(json!({}))
                .await
                .assert_forbidden();
            app.delete(format!("{base}/{path}"))
                .acting_as(&s.alpha_user)
                .await
                .assert_forbidden();
        }
        let kept = Product::find_or_fail(bolt.id).await?;
        assert_eq!(kept.name, bolt.name);
        assert_eq!(kept.sale_price, None);
        assert_eq!(kept.owner_company_id, bolt.owner_company_id);
        assert!(kept.active);
    }
    assert_eq!(CompanyProduct::query().count().await?, 0);
    assert_eq!(AuditLog::query().count().await?, audit_before);

    Ok(())
}

#[laravel::test]
async fn a_crafted_owner_is_ignored_on_create(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;
    let new_product = |sku: &str| {
        json!({
            "name": "Hex bolt",
            "sku": sku,
            "barcode": null,
            "category_id": null,
            "product_type": "stocked",
            "unit_category_id": UnitCategory::COUNT,
            "stock_unit_id": Unit::PCS,
            "purchase_unit_id": Unit::PCS,
            "description": null,
            "owner_company_id": s.beta.id,
        })
    };

    // Anyone, a super admin included: the company it's created in owns it.
    for (user, sku) in [(&s.alpha_user, "HB-1"), (&admin, "HB-2")] {
        app.post("/alpha/products")
            .acting_as(user)
            .json(new_product(sku))
            .await
            .assert_redirect();
        // Both are named "Hex bolt": the newest is the one just created.
        let created = Product::query().order_by(Product::id.desc()).first_or_fail().await?;
        assert_eq!(created.owner_company_id, s.alpha.id, "{sku}");
        let logs = entries("product", created.id).await?;
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].company_id, Some(s.alpha.id));
        assert_eq!(logs[0].owner_company_id, Some(s.alpha.id));
    }

    Ok(())
}

/// The owner field isn't read from anyone but a super admin, so whatever it holds can't fail
/// their save.
#[laravel::test]
async fn the_owner_field_never_fails_a_save_from_anyone_else(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    for (index, owner) in [
        json!("abc"),
        json!(1.5),
        json!(-1),
        json!(true),
        json!([s.beta.id]),
        json!({ "id": s.beta.id }),
        json!(""),
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("Hex bolt M8 v{index}");
        let saved = save_product(
            &app,
            &s.alpha_user,
            "alpha",
            &bolt,
            json!({ "name": name, "owner_company_id": owner }),
        )
        .await?;
        assert_eq!(saved.name, name, "saved with owner {owner}");
        assert_eq!(saved.owner_company_id, s.alpha.id);
    }

    Ok(())
}

#[laravel::test]
async fn a_super_admins_owner_field_is_validated(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let url = format!("/alpha/products/{}", bolt.id);

    for owner in [json!("abc"), json!(1.5), json!([s.beta.id]), json!({ "id": s.beta.id })] {
        app.put(&url)
            .acting_as(&admin)
            .json(edit_form(
                &bolt,
                json!({ "name": "Renamed", "owner_company_id": owner }),
            ))
            .await
            .assert_invalid(&["owner_company_id"]);
    }
    let kept = Product::find_or_fail(bolt.id).await?;
    assert_eq!((kept.name.as_str(), kept.owner_company_id), ("Hex bolt M8", s.alpha.id));

    // Empty keeps the owner.
    let saved = save_product(&app, &admin, "alpha", &bolt, json!({ "owner_company_id": null })).await?;
    assert_eq!(saved.owner_company_id, s.alpha.id);

    Ok(())
}

#[laravel::test]
async fn a_super_admin_cannot_hand_a_product_to_an_inactive_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin().await?;
    let closed = create!(Company::factory() { name: "Closed Co", code: "closed", is_active: false }).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&admin)
        .json(edit_form(&bolt, json!({ "owner_company_id": closed.id })))
        .await
        .assert_invalid(&["owner_company_id"]);
    assert_eq!(Product::find_or_fail(bolt.id).await?.owner_company_id, s.alpha.id);

    // A product an inactive company already owns still saves, keeping that owner.
    let kept = product(&closed, "Lag screw", "LS-1").await?;
    let saved = save_product(
        &app,
        &admin,
        "alpha",
        &kept,
        json!({ "name": "Lag screw 6 mm", "owner_company_id": closed.id }),
    )
    .await?;
    assert_eq!(
        (saved.name.as_str(), saved.owner_company_id),
        ("Lag screw 6 mm", closed.id)
    );

    Ok(())
}

#[laravel::test]
async fn a_usd_company_keeps_php_until_it_changes_the_price(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@review.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@review.test").await?;
    use_currency(&s.beta, "USD").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    let bolt = save_product(&app, &ana, "alpha", &bolt, json!({ "sale_price": "12.50" })).await?;
    assert_eq!(bolt.price_currency.as_deref(), Some("PHP"));
    let before = entries("product", bolt.id).await?.len();

    // A rename from Beta with the price typed at another scale keeps the PHP price and logs only
    // the name.
    let bolt = save_product(
        &app,
        &ben,
        "beta",
        &bolt,
        json!({ "name": "Hex bolt M8 zinc", "sale_price": "12.5" }),
    )
    .await?;
    assert_eq!(bolt.price_currency.as_deref(), Some("PHP"));
    assert_eq!(bolt.sale_price, Some("12.50".parse::<Decimal>()?));
    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), before + 1);
    let fields: Vec<&str> = logs[before].changes.0.iter().map(|c| c.field.as_str()).collect();
    assert_eq!(fields, ["Name"]);

    // Beta's list has no price for it; Alpha's uses the shared one.
    assert_eq!(
        listed_prices(&app, &ben, "/beta/products").await,
        [row("HB-M8", None, None)]
    );
    assert_eq!(
        listed_prices(&app, &ana, "/alpha/products").await,
        [row("HB-M8", Some("12.5000"), Some("shared"))]
    );

    // Beta changing the price makes it a USD price: now Alpha has none.
    let bolt = save_product(&app, &ben, "beta", &bolt, json!({ "sale_price": "12.51" })).await?;
    assert_eq!(bolt.price_currency.as_deref(), Some("USD"));
    let logs = entries("product", bolt.id).await?;
    let last = logs.last().unwrap();
    assert_eq!(last.changes.0.len(), 1);
    assert_eq!(last.changes.0[0].field, Product::SHARED_SALE_PRICE);
    assert_eq!(last.changes.0[0].old.as_deref(), Some("PHP 12.50"));
    assert_eq!(last.changes.0[0].new.as_deref(), Some("USD 12.51"));
    assert_eq!(
        listed_prices(&app, &ben, "/beta/products").await,
        [row("HB-M8", Some("12.5100"), Some("shared"))]
    );
    assert_eq!(
        listed_prices(&app, &ana, "/alpha/products").await,
        [row("HB-M8", None, None)]
    );

    // A USD override in Beta and a PHP override in Alpha: each uses its own.
    set_price_here(&app, &ben, "beta", &bolt, json!("9.99")).await;
    set_price_here(&app, &ana, "alpha", &bolt, json!("500")).await;
    assert_eq!(
        listed_prices(&app, &ben, "/beta/products").await,
        [row("HB-M8", Some("9.9900"), Some("company"))]
    );
    assert_eq!(
        listed_prices(&app, &ana, "/alpha/products").await,
        [row("HB-M8", Some("500.0000"), Some("company"))]
    );

    // Clearing the shared price clears the currency and logs it with the old currency.
    let bolt = save_product(&app, &ben, "beta", &bolt, json!({ "sale_price": null })).await?;
    assert_eq!((bolt.sale_price, bolt.price_currency), (None, None));
    let last = entries("product", bolt.id).await?.pop().unwrap();
    assert_eq!(last.changes.0[0].old.as_deref(), Some("USD 12.51"));
    assert_eq!(last.changes.0[0].new, None);

    Ok(())
}

/// Ben's page loaded Alpha's shared PHP 10; Alpha then changed it to 11. Ben's rename from the
/// open page sends back the 10 it loaded, so Alpha's PHP 11 stays.
#[laravel::test]
async fn a_stale_page_never_relabels_the_shared_prices_currency(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@review.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@review.test").await?;
    use_currency(&s.beta, "USD").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let opened = save_product(&app, &ana, "alpha", &bolt, json!({ "sale_price": "10" })).await?;
    app.get(format!("/beta/products/{}", bolt.id))
        .acting_as(&ben)
        .await
        .assert_inertia()
        .equals("product.salePrice", "10.0000")
        .equals("product.priceCurrency", "PHP");

    save_product(&app, &ana, "alpha", &opened, json!({ "sale_price": "11" })).await?;
    let before = entries("product", bolt.id).await?.len();

    let saved = save_product(
        &app,
        &ben,
        "beta",
        &opened,
        json!({ "name": "Hex bolt M8 zinc", "sale_price_loaded": "10.0000" }),
    )
    .await?;
    assert_eq!(saved.name, "Hex bolt M8 zinc");
    assert_eq!(saved.sale_price, Some("11".parse::<Decimal>()?));
    assert_eq!(saved.price_currency.as_deref(), Some("PHP"));
    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), before + 1);
    let fields: Vec<&str> = logs[before].changes.0.iter().map(|c| c.field.as_str()).collect();
    assert_eq!(fields, ["Name"]);

    // A price Ben changes on that page is his, in Beta's currency.
    let saved = save_product(
        &app,
        &ben,
        "beta",
        &opened,
        json!({ "sale_price": "12", "sale_price_loaded": "10.0000" }),
    )
    .await?;
    assert_eq!(saved.sale_price, Some("12".parse::<Decimal>()?));
    assert_eq!(saved.price_currency.as_deref(), Some("USD"));

    // Clearing a price the page loaded empty, after another company set one, keeps that one too.
    let fresh = product(&s.alpha, "Lag screw", "LS-1").await?;
    save_product(&app, &ana, "alpha", &fresh, json!({ "sale_price": "3" })).await?;
    let saved = save_product(
        &app,
        &ben,
        "beta",
        &fresh,
        json!({ "name": "Lag screw 6 mm", "sale_price": null, "sale_price_loaded": null }),
    )
    .await?;
    assert_eq!(saved.name, "Lag screw 6 mm");
    assert_eq!(saved.sale_price, Some("3".parse::<Decimal>()?));
    assert_eq!(saved.price_currency.as_deref(), Some("PHP"));

    Ok(())
}

#[laravel::test]
async fn the_price_sort_and_source_follow_the_price_used_with_mixed_sources(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@review.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@review.test").await?;
    use_currency(&s.beta, "USD").await?;
    let a = product(&s.alpha, "A shared PHP 5", "A").await?;
    let b = product(&s.beta, "B shared USD 3", "B").await?;
    let c = product(&s.alpha, "C shared PHP 50, Beta 1", "C").await?;
    let d = product(&s.alpha, "D no price", "D").await?;
    let e = product(&s.beta, "E Beta 0", "E").await?;
    let f = product(&s.beta, "F shared USD 3", "F").await?;
    save_product(&app, &ana, "alpha", &a, json!({ "sale_price": "5" })).await?;
    save_product(&app, &ben, "beta", &b, json!({ "sale_price": "3" })).await?;
    save_product(&app, &ana, "alpha", &c, json!({ "sale_price": "50" })).await?;
    set_price_here(&app, &ben, "beta", &c, json!("1")).await;
    set_price_here(&app, &ben, "beta", &e, json!("0")).await;
    save_product(&app, &ben, "beta", &f, json!({ "sale_price": "3.0000" })).await?;
    // A settings row without a price falls back to the shared one.
    app.post(format!("/beta/products/{}/company-archive", d.id))
        .acting_as(&ben)
        .json(json!({}))
        .await
        .assert_redirect();
    app.delete(format!("/beta/products/{}/company-archive", d.id))
        .acting_as(&ben)
        .await
        .assert_redirect();
    let _ = (b, f);

    assert_eq!(
        listed_prices(&app, &ben, "/beta/products?sort=price").await,
        [
            row("E", Some("0.0000"), Some("company")),
            row("C", Some("1.0000"), Some("company")),
            row("B", Some("3.0000"), Some("shared")),
            row("F", Some("3.0000"), Some("shared")),
            row("A", None, None),
            row("D", None, None),
        ]
    );
    assert_eq!(
        listed_prices(&app, &ben, "/beta/products?sort=-price").await,
        [
            row("B", Some("3.0000"), Some("shared")),
            row("F", Some("3.0000"), Some("shared")),
            row("C", Some("1.0000"), Some("company")),
            row("E", Some("0.0000"), Some("company")),
            row("A", None, None),
            row("D", None, None),
        ]
    );
    assert_eq!(
        listed_prices(&app, &ana, "/alpha/products?sort=price").await,
        [
            row("A", Some("5.0000"), Some("shared")),
            row("C", Some("50.0000"), Some("shared")),
            row("B", None, None),
            row("D", None, None),
            row("E", None, None),
            row("F", None, None),
        ]
    );
    assert_eq!(
        listed_prices(&app, &ana, "/alpha/products?sort=-price").await,
        [
            row("C", Some("50.0000"), Some("shared")),
            row("A", Some("5.0000"), Some("shared")),
            row("B", None, None),
            row("D", None, None),
            row("E", None, None),
            row("F", None, None),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn used_by_lists_every_other_company_with_a_row_and_never_the_current_one(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let gamma = gamma().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@review.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@review.test").await?;
    let gus = manager_of(&gamma, "Gus Gamma", "gus@review.test").await?;
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;
    let used_by = async |user: &User, code: &str| -> Value {
        let page = app
            .get(format!("/{code}/products/{}", bolt.id))
            .acting_as(user)
            .await
            .assert_ok()
            .assert_inertia();
        page.prop("product.usedBy").cloned().expect("usedBy")
    };
    let company = |c: &Company| json!({ "id": c.id, "name": c.name });

    // Owning it isn't using it; archiving it everywhere makes no row.
    assert_eq!(used_by(&ana, "alpha").await, json!([]));
    app.post(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&ana)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(used_by(&ana, "alpha").await, json!([]));
    assert_eq!(used_by(&ben, "beta").await, json!([]));

    set_price_here(&app, &gus, "gamma", &bolt, json!("4")).await;
    app.post(format!("/beta/products/{}/company-archive", bolt.id))
        .acting_as(&ben)
        .json(json!({}))
        .await
        .assert_redirect();

    assert_eq!(used_by(&ana, "alpha").await, json!([company(&s.beta), company(&gamma)]));
    assert_eq!(used_by(&ben, "beta").await, json!([company(&gamma)]));
    assert_eq!(used_by(&gus, "gamma").await, json!([company(&s.beta)]));

    // A company that's no longer active isn't listed.
    let mut closed = gamma.clone();
    app::audit::transaction(async || {
        laravel::model::update!(closed { is_active: false }).await?;
        Ok(())
    })
    .await?;
    assert_eq!(used_by(&ana, "alpha").await, json!([company(&s.beta)]));
    assert_eq!(used_by(&ben, "beta").await, json!([]));

    Ok(())
}
