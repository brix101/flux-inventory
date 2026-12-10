//! Sprint 13 slice 3 (automatic SKUs on create): every new product, in any company and from
//! Duplicate too, gets the next SKU of the current company's series; a SKU sent with the form is
//! ignored, while editing a SKU afterwards works as before.

use crate::support::{
    TwoCompanies, assert_cannot_reach, edit_form, entries, join, product, put_in_groups, two_companies,
};
use app::audit::FieldChange;
use app::models::{AuditLog, Company, Product, Unit, UnitCategory, User};
use laravel::db;
use laravel::model::create;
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

/// The new-product form as the page sends it: no SKU.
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

/// Creates a product through the form as `user` in `company`, and returns it as stored.
async fn create_product(app: &Application, user: &User, company: &str, form: Value) -> laravel::Result<Product> {
    let name = form["name"].as_str().expect("a name").to_owned();
    app.post(format!("/{company}/products"))
        .acting_as(user)
        .json(form)
        .await
        .assert_redirect();
    Product::query().filter(Product::name.eq(name)).first_or_fail().await
}

async fn product_count() -> laravel::Result<u64> {
    Product::query().count().await
}

#[laravel::test]
async fn new_products_share_one_series_across_companies(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    let first = create_product(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8")).await?;
    let second = create_product(&app, &s.beta_user, "beta", new_form("Hex nut M8")).await?;
    let third = create_product(&app, &s.alpha_user, "alpha", new_form("Washer M8")).await?;

    assert_eq!([first.sku, second.sku, third.sku], ["P2600001", "P2600002", "P2600003"]);

    Ok(())
}

#[laravel::test]
async fn creating_redirects_to_the_new_product_page_showing_its_sku(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    let response = app
        .post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(new_form("Hex bolt M8"))
        .await;
    let bolt = Product::query()
        .filter(Product::name.eq("Hex bolt M8"))
        .first_or_fail()
        .await?;
    response.assert_redirect_to(format!("/alpha/products/{}", bolt.id));

    app.get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("products/Form")
        .equals("product.sku", "P2600001");

    Ok(())
}

#[laravel::test]
async fn a_sku_sent_with_a_new_product_is_ignored(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    product(&s.alpha, "Existing", "HB-M8").await?;

    // Neither a free SKU, one already in use nor one too long (which the edit form would refuse)
    // matters.
    let typed = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(new_form("Typed"), json!({ "sku": "MINE-1" })),
    )
    .await?;
    let taken = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(new_form("Taken"), json!({ "sku": "hb-m8" })),
    )
    .await?;
    let empty = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(new_form("Empty"), json!({ "sku": "" })),
    )
    .await?;
    let long = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(new_form("Long"), json!({ "sku": "S".repeat(65) })),
    )
    .await?;

    assert_eq!(
        [typed.sku, taken.sku, empty.sku, long.sku],
        ["P2600001", "P2600002", "P2600003", "P2600004"]
    );
    assert!(
        Product::query()
            .filter(Product::sku.eq("MINE-1"))
            .first()
            .await?
            .is_none(),
        "the typed SKU was never saved"
    );

    Ok(())
}

#[laravel::test]
async fn a_create_with_no_sku_succeeds(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(new_form("Hex bolt M8"))
        .await
        .assert_redirect();
    assert_eq!(product_count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn a_duplicate_gets_the_next_sku(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8")).await?;

    // The Duplicate page copies the details but never the SKU, and sends no next-SKU preview.
    let response = app
        .get(format!("/alpha/products/create?from={}", bolt.id))
        .acting_as(&s.alpha_user)
        .await;
    response
        .assert_ok()
        .assert_inertia()
        .component("products/Form")
        .equals("product", Value::Null)
        .equals("copy.name", "Hex bolt M8 (copy)")
        .missing("copy.sku")
        .missing("nextSku");

    // The page posts the copy without a SKU.
    let copy = create_product(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8 (copy)")).await?;
    assert_eq!(copy.sku, "P2600002");

    Ok(())
}

#[laravel::test]
async fn the_new_product_page_has_no_sku_to_show(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    let response = app.get("/alpha/products/create").acting_as(&s.alpha_user).await;
    response
        .assert_ok()
        .assert_inertia()
        .component("products/Form")
        .equals("product", Value::Null)
        .equals("copy", Value::Null)
        .missing("nextSku");

    Ok(())
}

#[laravel::test]
async fn an_update_never_changes_the_sku(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8")).await?;
    product(&s.alpha, "Other", "OTHER-1").await?;

    let mut missing = edit_form(&bolt, json!({ "name": "Renamed by a form without a SKU" }));
    missing.as_object_mut().expect("an object").remove("sku");
    let mut forms = vec![missing];
    for (i, sku) in [
        json!("NEW-1"),
        json!("other-1"),
        json!(""),
        Value::Null,
        json!(12345),
        json!({ "x": 1 }),
        json!("S".repeat(65)),
    ]
    .into_iter()
    .enumerate()
    {
        forms.push(edit_form(&bolt, json!({ "name": format!("Renamed {i}"), "sku": sku })));
    }
    for form in forms {
        let name = form["name"].as_str().expect("a name").to_owned();
        app.put(format!("/alpha/products/{}", bolt.id))
            .acting_as(&s.alpha_user)
            .json(form)
            .await
            .assert_redirect();
        let saved = Product::find_or_fail(bolt.id).await?;
        assert_eq!((saved.name.as_str(), saved.sku.as_str()), (name.as_str(), "P2600001"));
    }

    // History never shows a SKU change: only the created entry names the SKU.
    let sku_lines: Vec<(String, Option<String>)> = entries("product", bolt.id)
        .await?
        .into_iter()
        .flat_map(|entry| {
            entry
                .changes
                .0
                .into_iter()
                .map(move |change| (entry.event.clone(), change))
        })
        .filter(|(_, change)| change.field == "SKU")
        .map(|(event, change)| (event, change.new))
        .collect();
    assert_eq!(sku_lines, [("created".to_owned(), Some("P2600001".to_owned()))]);

    Ok(())
}

/// A product whose SKU is of the series already (an imported one, Sprint 22): the next generated
/// SKU jumps past it, in any letter case.
#[laravel::test]
async fn the_next_sku_jumps_past_a_higher_existing_one(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let bolt = create_product(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8")).await?;
    assert_eq!(bolt.sku, "P2600001");
    product(&s.alpha, "Imported", "p2600010").await?;

    let nut = create_product(&app, &s.alpha_user, "alpha", new_form("Hex nut M8")).await?;
    assert_eq!(nut.sku, "P2600011");

    Ok(())
}

#[laravel::test]
async fn a_generated_sku_taken_at_the_same_moment_says_save_again(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    product(&s.alpha, "Typed first", "P2600001").await?;
    // As if the typed SKU was saved after the counter handed out its number: the counter row
    // comes back one too low, so the generated SKU is the one just taken.
    db::query!(
        "create function test_counter_too_low() returns trigger language plpgsql as $$ \
         begin new.next_number := 2; return new; end $$"
    )
    .statement()
    .await?;
    db::query!(
        "create trigger test_counter_too_low before insert or update on sku_sequences \
         for each row execute function test_counter_too_low()"
    )
    .statement()
    .await?;
    let logs = AuditLog::query().count().await?;

    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(new_form("Racer"))
        .await
        .assert_invalid_messages(&[("sku", "P2600001 was just taken by another product. Save again.")]);
    assert!(
        Product::query()
            .filter(Product::name.eq("Racer"))
            .first()
            .await?
            .is_none()
    );
    assert_eq!(AuditLog::query().count().await?, logs, "the refused save logs nothing");

    db::query!("drop trigger test_counter_too_low on sku_sequences")
        .statement()
        .await?;
    let saved = create_product(&app, &s.alpha_user, "alpha", new_form("Racer")).await?;
    assert_eq!(saved.sku, "P2600002", "saving again takes a later number");

    Ok(())
}

/// A unique clash on the barcode inside the save, after `next_sku` took a number, is not reported
/// as a taken SKU: `explain_taken_sku` passes it on to the barcode re-check, and the number goes
/// back. Tests share one connection, so the clash can't come from a second, committed save: the
/// trigger puts an existing barcode into the insert, the rollback undoes it, and the re-check
/// then finds no clash to name (in a real race it names the barcode, as the check does).
#[laravel::test]
async fn a_barcode_clash_inside_the_save_is_not_a_taken_sku_and_gives_the_number_back(
    app: Application,
) -> laravel::Result<()> {
    let s = managers(&app).await?;
    create!(Product::factory() { name: "Labelled", sku: "OTHER-1", barcode: Some("4801234567890"), owner_company: &s.alpha })
        .await?;
    db::query!(
        "create function test_barcode_clash() returns trigger language plpgsql as $$ \
         begin if new.name = 'Racer' then new.barcode := '4801234567890'; end if; return new; end $$"
    )
    .statement()
    .await?;
    db::query!(
        "create trigger test_barcode_clash before insert on products \
         for each row execute function test_barcode_clash()"
    )
    .statement()
    .await?;
    let logs = AuditLog::query().count().await?;

    let response = app
        .post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(with(new_form("Racer"), json!({ "barcode": "4809999999999" })))
        .await;
    assert!(
        !response.text().contains("just taken"),
        "a barcode clash is never a taken SKU: {}",
        response.text()
    );
    assert_ne!(response.status().as_u16() / 100, 2, "refused");
    assert_ne!(response.status().as_u16() / 100, 3, "refused");
    assert!(
        Product::query()
            .filter(Product::name.eq("Racer"))
            .first()
            .await?
            .is_none()
    );
    assert_eq!(AuditLog::query().count().await?, logs, "the refused save logs nothing");

    db::query!("drop trigger test_barcode_clash on products")
        .statement()
        .await?;
    let next = create_product(&app, &s.alpha_user, "alpha", new_form("Next")).await?;
    assert_eq!(next.sku, "P2600001", "the number went back with the failed save");

    Ok(())
}

#[laravel::test]
async fn a_barcode_clash_still_names_the_barcode_and_gives_the_number_back(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    create!(Product::factory() { name: "Labelled", sku: "OTHER-1", barcode: Some("4801234567890"), owner_company: &s.alpha })
        .await?;

    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(with(new_form("Clash"), json!({ "barcode": "4801234567890" })))
        .await
        .assert_invalid_messages(&[("barcode", "Already used by Labelled.")]);
    assert!(
        Product::query()
            .filter(Product::name.eq("Clash"))
            .first()
            .await?
            .is_none()
    );

    let next = create_product(&app, &s.alpha_user, "alpha", new_form("Next")).await?;
    assert_eq!(next.sku, "P2600001", "the refused save took no number");

    Ok(())
}

#[laravel::test]
async fn the_created_entry_shows_the_generated_sku(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let bolt = create_product(
        &app,
        &s.alpha_user,
        "alpha",
        with(new_form("Hex bolt M8"), json!({ "sku": "TYPED" })),
    )
    .await?;

    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].event, "created");
    assert_eq!(logs[0].user_id, Some(s.alpha_user.id));
    let sku: Vec<&FieldChange> = logs[0]
        .changes
        .0
        .iter()
        .filter(|change| change.field == "SKU")
        .collect();
    assert_eq!(
        sku,
        [&FieldChange {
            field: "SKU".to_owned(),
            old: None,
            new: Some("P2600001".to_owned()),
        }]
    );

    Ok(())
}

#[laravel::test]
async fn the_sku_comes_from_the_company_in_the_url(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let beta = use_own_prefix(&s.beta, "BETA-").await?;
    assert_eq!(beta.sku_prefix, "BETA-");

    let alpha_made = create_product(&app, &s.alpha_user, "alpha", new_form("From Alpha")).await?;
    let beta_made = create_product(&app, &s.beta_user, "beta", new_form("From Beta")).await?;

    assert_eq!(alpha_made.sku, "P2600001");
    assert_eq!(beta_made.sku, "BETA-00001");

    Ok(())
}

#[laravel::test]
async fn members_of_another_company_cannot_create_there(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;

    assert_cannot_reach(&app, &s.alpha_user, "/beta/products/create").await;
    let status = app
        .post("/beta/products")
        .acting_as(&s.alpha_user)
        .json(new_form("Sneaky"))
        .await
        .status()
        .as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    assert_eq!(product_count().await?, 0);

    // Nothing was counted either: Beta's own first product is still the first.
    let first = create_product(&app, &s.beta_user, "beta", new_form("Beta's own")).await?;
    assert_eq!(first.sku, "P2600001");

    Ok(())
}

#[laravel::test]
async fn creating_needs_products_create_and_updating_needs_catalog_edit(app: Application) -> laravel::Result<()> {
    let s = managers(&app).await?;
    let viewer = create!(User::factory() { name: "Vic Viewer", email: "vic@viewer.test" }).await?;
    join(&s.alpha, &viewer).await?;
    put_in_groups(&s.alpha, &viewer, &["inventory_user"]).await?;

    app.post("/alpha/products")
        .acting_as(&viewer)
        .json(new_form("Refused"))
        .await
        .assert_forbidden();
    assert_eq!(product_count().await?, 0);

    let bolt = create_product(&app, &s.alpha_user, "alpha", new_form("Hex bolt M8")).await?;
    assert_eq!(bolt.sku, "P2600001", "the refused create took no number");
    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&viewer)
        .json(edit_form(&bolt, json!({ "sku": "NEW-1" })))
        .await
        .assert_forbidden();
    assert_eq!(Product::find_or_fail(bolt.id).await?.sku, "P2600001");

    Ok(())
}

/// Gives the company its own SKU prefix, as Settings → Company saves it.
async fn use_own_prefix(company: &Company, prefix: &str) -> laravel::Result<Company> {
    let mut company = company.clone();
    app::audit::transaction(async || laravel::model::update!(company { sku_prefix: prefix }).await).await?;
    Ok(company)
}
