//! Sprint 13 slice 3, tester's edges: automatic SKUs on create tried with crafted input, form
//! posts, custom patterns and the Manila new year through HTTP, Duplicate of hidden or archived
//! products, refused creates that must take no number, permissions and isolation.

use crate::support::{TwoCompanies, edit_form, entries, join, product, put_in_groups, two_companies};
use app::models::{AuditLog, Company, Group, GroupPermission, GroupUser, Product, Unit, UnitCategory, User};
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

/// Both members manage the catalog in their own company, on 1 June 2026 (Manila).
async fn managers(app: &Application) -> laravel::Result<TwoCompanies> {
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager"]).await?;
    Ok(s)
}

fn new_form(name: &str) -> Value {
    json!({
        "name": name,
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

async fn create_in(app: &Application, user: &User, company: &str, form: Value) -> laravel::Result<Product> {
    let name = form["name"].as_str().expect("a name").to_owned();
    app.post(format!("/{company}/products"))
        .acting_as(user)
        .json(form)
        .await
        .assert_redirect();
    Product::query().filter(Product::name.eq(name)).first_or_fail().await
}

async fn use_prefix(company: &Company, prefix: &str, padding: i16) -> laravel::Result<()> {
    let mut company = company.clone();
    app::audit::transaction(async || {
        update!(company {
            sku_prefix: prefix,
            sku_padding: padding,
        })
        .await
    })
    .await
}

/// A member of Alpha holding exactly `permissions` (one custom group).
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

/// Whether any key named `sku` (any case) or any string starting with the series' prefix shows
/// anywhere in `value`.
fn mentions_a_sku(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, value)| {
            key.eq_ignore_ascii_case("sku") || key.eq_ignore_ascii_case("nextSku") || mentions_a_sku(value)
        }),
        Value::Array(items) => items.iter().any(mentions_a_sku),
        Value::String(text) => text.starts_with("P26"),
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------
// Crafted SKUs on create
// ---------------------------------------------------------------------------------------------

/// "A SKU sent anyway is ignored": a crafted client sending a SKU of another JSON type must not
/// have its create refused over a field the server never reads.
#[laravel::test]
async fn a_sku_sent_as_a_non_string_is_ignored(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    let sent = [
        json!(12345),
        json!(true),
        json!(["MINE-1", "MINE-2"]),
        json!({ "value": "MINE-1" }),
    ];
    let mut statuses = Vec::new();
    for (i, sku) in sent.iter().enumerate() {
        let status = app
            .post("/alpha/products")
            .acting_as(&s.alpha_user)
            .json(with(new_form(&format!("Crafted {i}")), json!({ "sku": sku })))
            .await
            .status()
            .as_u16();
        statuses.push((sku.to_string(), status));
    }
    assert!(
        statuses.iter().all(|(_, status)| *status == 302 || *status == 303),
        "every create should succeed, got {statuses:?}"
    );
    let mut skus: Vec<String> = Product::query().get().await?.into_iter().map(|p| p.sku).collect();
    skus.sort();
    assert_eq!(skus, ["P2600001", "P2600002", "P2600003", "P2600004"]);

    Ok(())
}

#[laravel::test]
async fn a_very_long_or_odd_string_sku_is_ignored(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    let long = create_in(
        &app,
        &s.alpha_user,
        "alpha",
        with(new_form("Long"), json!({ "sku": "S".repeat(100_000) })),
    )
    .await?;
    let nul = create_in(
        &app,
        &s.alpha_user,
        "alpha",
        with(new_form("Nul"), json!({ "sku": "A\u{0}B" })),
    )
    .await?;
    let null = create_in(
        &app,
        &s.alpha_user,
        "alpha",
        with(new_form("Null"), json!({ "sku": null })),
    )
    .await?;
    assert_eq!([long.sku, nul.sku, null.sku], ["P2600001", "P2600002", "P2600003"]);

    Ok(())
}

#[laravel::test]
async fn a_form_post_create_ignores_the_sku(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let stock_unit = Unit::PCS.to_string();
    let count = UnitCategory::COUNT.to_string();

    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .from("/alpha/products/create")
        .form([
            ("name", "Form bolt"),
            ("sku", "FORM-1"),
            ("product_type", "stocked"),
            ("unit_category_id", count.as_str()),
            ("stock_unit_id", stock_unit.as_str()),
            ("purchase_unit_id", stock_unit.as_str()),
        ])
        .await
        .assert_redirect();
    let made = Product::query()
        .filter(Product::name.eq("Form bolt"))
        .first_or_fail()
        .await?;
    assert_eq!(made.sku, "P2600001");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Update never reads the SKU (also through a spoofed PUT)
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_spoofed_put_from_a_form_ignores_the_sku(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let bolt = create_in(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8")).await?;
    let stock_unit = Unit::PCS.to_string();
    let count = UnitCategory::COUNT.to_string();
    let long = "S".repeat(65);

    for sku in [long.as_str(), ""] {
        let response = app
            .post(format!("/alpha/products/{}", bolt.id))
            .acting_as(&s.alpha_user)
            .from(&format!("/alpha/products/{}", bolt.id))
            .form([
                ("_method", "PUT"),
                ("name", "Hex bolt M8 zinc"),
                ("sku", sku),
                ("product_type", "stocked"),
                ("unit_category_id", count.as_str()),
                ("stock_unit_id", stock_unit.as_str()),
                ("purchase_unit_id", stock_unit.as_str()),
            ])
            .await;
        assert!(
            response.status().as_u16() < 500,
            "a {}-character SKU gave {}",
            sku.len(),
            response.status()
        );
        response.assert_redirect();
        let saved = Product::find_or_fail(bolt.id).await?;
        assert_eq!(
            (saved.name.as_str(), saved.sku.as_str()),
            ("Hex bolt M8 zinc", "P2600001"),
            "a {}-character SKU",
            sku.len()
        );
    }

    Ok(())
}

#[laravel::test]
async fn an_update_with_a_non_string_sku_is_ignored(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let bolt = create_in(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8")).await?;

    for sku in [json!(42), json!(["A"]), json!({ "a": 1 })] {
        let status = app
            .put(format!("/alpha/products/{}", bolt.id))
            .acting_as(&s.alpha_user)
            .json(edit_form(&bolt, json!({ "sku": sku })))
            .await
            .status()
            .as_u16();
        assert_eq!(status, 302, "{sku}");
    }
    assert_eq!(Product::find_or_fail(bolt.id).await?.sku, "P2600001");

    Ok(())
}

#[laravel::test]
async fn an_existing_sku_differing_only_in_case_from_the_next_generated_one_is_jumped(
    app: Application,
) -> laravel::Result<()> {
    let s = managers(&app).await?;
    create_in(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8")).await?;
    // As an imported SKU (Sprint 22) could be; the app itself never changes one.
    product(&s.alpha, "Imported", "p2600002").await?;

    let nut = create_in(&app, &s.alpha_user, "alpha", new_form("Hex nut M8")).await?;
    assert_eq!(nut.sku, "P2600003");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Refused creates take no number
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn creates_refused_for_other_reasons_take_no_number(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let logs = AuditLog::query().count().await?;
    let post = |form: Value| app.post("/alpha/products").acting_as(&s.alpha_user).json(form);

    post(with(new_form("No name"), json!({ "name": "" })))
        .await
        .assert_invalid(&["name"]);
    post(with(new_form("Wrong unit"), json!({ "stock_unit_id": Unit::KG })))
        .await
        .assert_invalid(&["stock_unit_id"]);
    post(with(new_form("Tampered category"), json!({ "category_id": 999_999 })))
        .await
        .assert_invalid(&["category_id"]);
    post(with(new_form("Bad type"), json!({ "product_type": "nonsense" })))
        .await
        .assert_invalid(&["product_type"]);
    post(with(new_form("Bad barcode"), json!({ "barcode": "48-00" })))
        .await
        .assert_invalid(&["barcode"]);

    assert_eq!(Product::query().count().await?, 0);
    assert_eq!(
        AuditLog::query().count().await?,
        logs,
        "refused creates write no history"
    );
    let first = create_in(&app, &s.alpha_user, "alpha", new_form("First")).await?;
    assert_eq!(first.sku, "P2600001");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Permissions and isolation
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn products_create_alone_creates_but_cannot_update(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let creator = member_with(&s, "creator@member.test", &["products:create", "products:view"]).await?;

    let made = create_in(&app, &creator, "alpha", new_form("By creator")).await?;
    assert_eq!(made.sku, "P2600001");

    app.put(format!("/alpha/products/{}", made.id))
        .acting_as(&creator)
        .json(edit_form(&made, json!({ "name": "Renamed", "sku": "MINE-1" })))
        .await
        .assert_forbidden();
    let made = Product::find_or_fail(made.id).await?;
    assert_eq!((made.name.as_str(), made.sku.as_str()), ("By creator", "P2600001"));

    Ok(())
}

#[laravel::test]
async fn catalog_edit_alone_saves_other_fields_but_never_the_sku_and_cannot_create(
    app: Application,
) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let editor = member_with(&s, "editor@member.test", &["catalog:edit", "products:view"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post("/alpha/products")
        .acting_as(&editor)
        .json(new_form("Refused"))
        .await
        .assert_forbidden();
    app.get("/alpha/products/create")
        .acting_as(&editor)
        .await
        .assert_forbidden();

    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&editor)
        .json(edit_form(
            &bolt,
            json!({ "name": "Hex bolt M8 zinc", "sku": "HB-M8-ZINC" }),
        ))
        .await
        .assert_redirect();
    let saved = Product::find_or_fail(bolt.id).await?;
    assert_eq!((saved.name.as_str(), saved.sku.as_str()), ("Hex bolt M8 zinc", "HB-M8"));
    let lines: Vec<String> = entries("product", bolt.id)
        .await?
        .into_iter()
        .flat_map(|entry| entry.changes.0)
        .filter(|change| change.old.is_some())
        .map(|change| change.field)
        .collect();
    assert_eq!(lines, ["Name"], "the update logs the name only");

    let next = create_in(&app, &s.alpha_user, "alpha", new_form("Next")).await?;
    assert_eq!(next.sku, "P2600001", "the refused create took no number");

    Ok(())
}

#[laravel::test]
async fn a_super_admin_creates_with_the_url_companys_series(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    use_prefix(&s.beta, "BETA-", 5).await?;
    let admin = create!(User::factory() { name: "Ada Admin", email: "ada@admin.test", is_super_admin: true }).await?;

    let made = create_in(&app, &admin, "beta", new_form("By admin")).await?;
    assert_eq!(made.sku, "BETA-00001");

    Ok(())
}

#[laravel::test]
async fn a_member_of_both_companies_gets_the_series_of_the_company_in_the_url(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    // Alpha is this member's default company and has its own pattern; Beta stays on `P{yy}`.
    use_prefix(&s.alpha, "ALP-{yy}-", 5).await?;
    join(&s.beta, &s.alpha_user).await?;
    put_in_groups(&s.beta, &s.alpha_user, &["inventory_manager"]).await?;

    let in_beta = create_in(&app, &s.alpha_user, "beta", new_form("Made in Beta")).await?;
    let in_alpha = create_in(&app, &s.alpha_user, "alpha", new_form("Made in Alpha")).await?;
    assert_eq!(in_beta.sku, "P2600001");
    assert_eq!(in_alpha.sku, "ALP-26-00001");
    assert_eq!(in_beta.owner_company_id, s.beta.id);

    Ok(())
}

#[laravel::test]
async fn an_alpha_member_cannot_create_in_beta_even_with_a_crafted_company_field(
    app: Application,
) -> laravel::Result<()> {
    let s = managers(&app).await?;
    use_prefix(&s.beta, "BETA-", 5).await?;

    let status = app
        .post("/beta/products")
        .acting_as(&s.alpha_user)
        .json(with(
            new_form("Sneaky"),
            json!({ "company_id": s.beta.id, "owner_company_id": s.beta.id }),
        ))
        .await
        .status()
        .as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    // A crafted company in Alpha's own create changes neither the series nor the owner.
    let own = create_in(
        &app,
        &s.alpha_user,
        "alpha",
        with(
            new_form("Own"),
            json!({ "company_id": s.beta.id, "owner_company_id": s.beta.id }),
        ),
    )
    .await?;
    assert_eq!(own.sku, "P2600001");
    assert_eq!(own.owner_company_id, s.alpha.id);
    assert_eq!(Product::query().count().await?, 1);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Custom patterns and dates through HTTP
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn custom_patterns_fill_in_through_the_form(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    use_prefix(&s.alpha, "ALP-{yy}-", 5).await?;
    let dashed = create_in(&app, &s.alpha_user, "alpha", new_form("Dashed")).await?;
    use_prefix(&s.alpha, "ALP{year}", 5).await?;
    let year = create_in(&app, &s.alpha_user, "alpha", new_form("Year")).await?;
    use_prefix(&s.alpha, "P{yy}{month}", 5).await?;
    let month = create_in(&app, &s.alpha_user, "alpha", new_form("Month")).await?;
    use_prefix(&s.alpha, "{yy}{month}-", 3).await?;
    let bare = create_in(&app, &s.alpha_user, "alpha", new_form("Bare")).await?;
    let beta = create_in(&app, &s.beta_user, "beta", new_form("Beta stays")).await?;

    assert_eq!(dashed.sku, "ALP-26-00001");
    assert_eq!(year.sku, "ALP202600001");
    assert_eq!(month.sku, "P260600001");
    assert_eq!(bare.sku, "2606-001");
    assert_eq!(
        beta.sku, "P2600001",
        "Alpha's P{{yy}}{{month}} SKU never moved Beta's P{{yy}} count"
    );

    Ok(())
}

#[laravel::test]
async fn the_manila_new_year_switches_the_series_through_the_form(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    // 15:59:59 UTC is still 31 December in Manila; 16:00 UTC is 1 January there.
    app.travel_to(at("2026-12-31T15:59:59Z"));
    let last = create_in(&app, &s.alpha_user, "alpha", new_form("Last of 2026")).await?;
    app.travel_to(at("2026-12-31T16:00:00Z"));
    let first = create_in(&app, &s.alpha_user, "alpha", new_form("First of 2027")).await?;
    let second = create_in(&app, &s.beta_user, "beta", new_form("Second of 2027")).await?;

    assert_eq!(last.sku, "P2600001");
    assert_eq!(first.sku, "P2700001");
    assert_eq!(second.sku, "P2700002");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Duplicate
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn duplicating_a_product_hidden_or_archived_elsewhere_gets_the_next_sku(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let hidden = product(&s.beta, "Hidden in Beta", "HID-1").await?;
    let archived = product(&s.beta, "Archived", "ARC-1").await?;
    app.post(format!("/beta/products/{}/company-archive", hidden.id))
        .acting_as(&s.beta_user)
        .json(json!({}))
        .await
        .assert_redirect();
    app.post(format!("/beta/products/{}/archive", archived.id))
        .acting_as(&s.beta_user)
        .json(json!({}))
        .await
        .assert_redirect();

    for source in [&hidden, &archived] {
        let response = app
            .get(format!("/alpha/products/create?from={}", source.id))
            .acting_as(&s.alpha_user)
            .await;
        response.assert_ok();
        let props = Value::Object(response.assert_inertia().page().props.clone());
        assert!(!mentions_a_sku(&props), "{}: {props}", source.name);
        assert!(!props.to_string().contains(&source.sku), "the source's SKU leaked");
    }

    let hidden_copy = create_in(&app, &s.alpha_user, "alpha", new_form("Hidden in Beta (copy)")).await?;
    let archived_copy = create_in(&app, &s.alpha_user, "alpha", new_form("Archived (copy)")).await?;
    assert_eq!([hidden_copy.sku, archived_copy.sku], ["P2600001", "P2600002"]);

    Ok(())
}

#[laravel::test]
async fn the_new_product_page_props_hold_no_sku_even_after_products_exist(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let bolt = create_in(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8")).await?;

    for url in [
        "/alpha/products/create".to_owned(),
        format!("/alpha/products/create?from={}", bolt.id),
    ] {
        let response = app.get(&url).acting_as(&s.alpha_user).await;
        response.assert_ok();
        let props = Value::Object(response.assert_inertia().page().props.clone());
        assert!(!mentions_a_sku(&props), "{url}: {props}");
    }

    Ok(())
}

#[laravel::test]
async fn duplicating_an_unknown_product_is_not_found_and_takes_no_number(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    app.get("/alpha/products/create?from=999999")
        .acting_as(&s.alpha_user)
        .await
        .assert_not_found();
    let made = create_in(&app, &s.alpha_user, "alpha", new_form("After")).await?;
    assert_eq!(made.sku, "P2600001");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_create_writes_exactly_one_entry_and_the_counter_none(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let before = AuditLog::query().count().await?;

    let bolt = create_in(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8")).await?;

    assert_eq!(
        AuditLog::query().count().await?,
        before + 1,
        "only the product's created entry"
    );
    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].company_id, Some(s.alpha.id));
    let fields: Vec<&str> = logs[0].changes.0.iter().map(|change| change.field.as_str()).collect();
    assert_eq!(fields.iter().filter(|field| **field == "SKU").count(), 1, "{fields:?}");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Two creates at once
// ---------------------------------------------------------------------------------------------

/// Tests run on one connection, so this only proves the handlers don't share state; the real
/// lock is covered by `numbering::next_sku`'s single statement (see `sku_numbering`).
#[laravel::test]
async fn two_creates_at_once_get_different_skus(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    let first = app
        .post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(new_form("At once A"));
    let second = app
        .post("/beta/products")
        .acting_as(&s.beta_user)
        .json(new_form("At once B"));
    let first = laravel::task::spawn(async move { first.await.status().as_u16() });
    let second = laravel::task::spawn(async move { second.await.status().as_u16() });
    let statuses = (first.await?, second.await?);
    assert!(statuses.0 < 400 && statuses.1 < 400, "{statuses:?}");

    let mut skus: Vec<String> = Product::query()
        .get()
        .await?
        .into_iter()
        .map(|product| product.sku)
        .collect();
    skus.sort();
    assert_eq!(skus, ["P2600001", "P2600002"]);

    Ok(())
}
