use crate::support::{
    edit_form, entries, gamma, manager_of, page_history, product, put_in_groups, save_product, two_companies,
    use_currency,
};
use app::audit::{self, Audited, FieldChange, Format};
use app::models::{AuditLog, Category, Company, Product, User};
use laravel::db::Value as DbValue;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::tz::TimeZone;
use serde_json::{Value, json};
use std::borrow::Cow;

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old: old.map(str::to_owned),
        new: new.map(str::to_owned),
    }
}

fn form(product: &Product, name: &str) -> Value {
    json!({
        "name": name,
        "sku": product.sku,
        "barcode": product.barcode,
        "category_id": product.category_id,
        "product_type": product.product_type,
        "unit_category_id": product.unit_category_id,
        "stock_unit_id": product.stock_unit_id,
        "purchase_unit_id": product.purchase_unit_id,
        "description": product.description,
    })
}

/// The Audit log page's rows for one record type.
async fn audit_log(app: &Application, user: &User, company: &Company, record_type: &str) -> Vec<Value> {
    let page = app
        .get(format!("/{}/settings/audit?record_type={record_type}", company.code))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia();
    rows(page.prop("entries.data"))
}

fn rows(prop: Option<&Value>) -> Vec<Value> {
    prop.and_then(Value::as_array).cloned().expect("a list prop")
}

#[laravel::test]
async fn renaming_a_product_writes_one_entry_in_the_editing_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let before = entries("product", bolt.id).await?.len();

    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&ana)
        .json(form(&bolt, "Hex bolt M8 zinc"))
        .await
        .assert_redirect();

    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), before + 1, "one save, one entry");
    let entry = &logs[before];
    assert_eq!(entry.event, "updated");
    assert_eq!(
        entry.company_id,
        Some(s.alpha.id),
        "logged in the company it was made from"
    );
    assert_eq!(entry.user_name, "Ana Reyes");
    assert_eq!(
        entry.changes.0,
        vec![change("Name", Some("Hex bolt M8"), Some("Hex bolt M8 zinc"))]
    );

    Ok(())
}

#[laravel::test]
async fn beta_sees_alphas_rename_of_an_alpha_product_on_its_page_but_not_in_its_audit_log(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@catalog.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&ana)
        .json(form(&bolt, "Hex bolt M8 zinc"))
        .await
        .assert_redirect();

    let history = page_history(&app, &ben, format!("/beta/products/{}", bolt.id)).await;
    let rename = history
        .iter()
        .find(|entry| entry["event"] == "updated" && entry["recordType"] == "product")
        .expect("Alpha's rename shows on Beta's product page");
    assert_eq!(rename["userName"], "Ana Reyes");
    assert!(rename.get("companyId").is_none(), "no company name or id on the entry");

    assert!(
        audit_log(&app, &ben, &s.beta, "product").await.is_empty(),
        "Beta's Audit log doesn't list Alpha's edit"
    );
    // Alpha made the edit and owns the product (its creation, made outside a request, shows too).
    let alpha_log = audit_log(&app, &ana, &s.alpha, "product").await;
    assert!(
        alpha_log
            .iter()
            .any(|row| row["event"] == "updated" && row["recordLabel"] == "Hex bolt M8 zinc"),
        "Alpha's Audit log lists its rename"
    );

    Ok(())
}

#[laravel::test]
async fn a_price_set_in_alpha_shows_only_in_alpha(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@catalog.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&ana)
        .json(json!({ "sale_price": "12.5" }))
        .await
        .assert_redirect();

    let alpha_history = page_history(&app, &ana, format!("/alpha/products/{}", bolt.id)).await;
    assert!(
        alpha_history
            .iter()
            .any(|entry| entry["recordType"] == "product_settings"),
        "Alpha's product page shows its price change"
    );
    assert_eq!(audit_log(&app, &ana, &s.alpha, "product_settings").await.len(), 1);

    let beta_history = page_history(&app, &ben, format!("/beta/products/{}", bolt.id)).await;
    assert!(
        beta_history
            .iter()
            .all(|entry| entry["recordType"] != "product_settings"),
        "Alpha's settings never show on Beta's product page"
    );
    assert!(audit_log(&app, &ben, &s.beta, "product_settings").await.is_empty());
    assert!(
        audit::history(s.beta.id, "product", bolt.id)
            .await?
            .iter()
            .all(|entry| serde_json::to_value(entry).unwrap()["recordType"] != "product_settings")
    );

    Ok(())
}

#[laravel::test]
async fn the_first_settings_save_lists_only_what_was_set(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&ana)
        .json(json!({ "sale_price": "12.5" }))
        .await
        .assert_redirect();

    let settings = app::models::CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("the first save creates the row");
    let logs = entries("product_settings", settings.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].event, "updated", "reads as a change, not a new record");
    assert_eq!(logs[0].company_id, Some(s.alpha.id));
    assert_eq!(
        (logs[0].subject_type.as_str(), logs[0].subject_id),
        ("product", bolt.id)
    );
    assert_eq!(logs[0].changes.0, vec![change("Sale price here", None, Some("12.50"))]);

    // A later change shows old and new, whatever scale they were saved with.
    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&ana)
        .json(json!({ "sale_price": "0.1235", "average_cost": "8" }))
        .await
        .assert_redirect();
    let logs = entries("product_settings", settings.id).await?;
    assert_eq!(logs.len(), 2);
    assert!(
        logs[1]
            .changes
            .0
            .contains(&change("Sale price here", Some("12.50"), Some("0.1235")))
    );
    assert!(
        logs[1]
            .changes
            .0
            .contains(&change("Average cost", Some("0.00"), Some("8.00")))
    );

    Ok(())
}

#[laravel::test]
async fn archiving_writes_product_archived_and_restoring_product_restored(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let before = entries("product", bolt.id).await?.len();

    app.post(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&ana)
        .await
        .assert_redirect();
    app.delete(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&ana)
        .await
        .assert_redirect();

    let logs = entries("product", bolt.id).await?;
    let events: Vec<&str> = logs[before..].iter().map(|log| log.event.as_str()).collect();
    assert_eq!(events, ["product.archived", "product.restored"]);
    assert_eq!(logs[before].company_id, Some(s.alpha.id));
    assert_eq!(logs[before].changes.0, vec![change("Active", Some("Yes"), Some("No"))]);

    Ok(())
}

#[laravel::test]
async fn hiding_a_product_here_writes_product_hidden_in_this_company_only(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(format!("/alpha/products/{}/company-archive", bolt.id))
        .acting_as(&ana)
        .await
        .assert_redirect();

    let settings = app::models::CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("hiding creates the row");
    let logs = entries("product_settings", settings.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].event, "product.hidden");
    assert_eq!(logs[0].company_id, Some(s.alpha.id));
    assert_eq!(logs[0].changes.0, vec![change("Active", None, Some("No"))]);

    app.delete(format!("/alpha/products/{}/company-archive", bolt.id))
        .acting_as(&ana)
        .await
        .assert_redirect();
    let logs = entries("product_settings", settings.id).await?;
    assert_eq!(logs.last().map(|log| log.event.as_str()), Some("product.shown"));

    Ok(())
}

#[laravel::test]
async fn shared_records_are_logged_in_the_request_company_or_none(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let created = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    let logs = entries("product", created.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].company_id, None, "outside a request there is no company");
    assert_eq!(
        audit::history(s.beta.id, "product", created.id).await?.len(),
        1,
        "a shared record's history shows in every company"
    );

    Ok(())
}

#[test]
fn the_catalog_types_are_filters_and_shared() {
    for record_type in ["product", "product_settings", "category", "unit"] {
        assert!(audit::RECORD_TYPES.contains(&record_type));
    }
    for event in [
        "product.archived",
        "product.restored",
        "product.hidden",
        "product.shown",
    ] {
        assert!(audit::EVENTS.contains(&event));
    }
    // Contacts (Sprint 9), supplier prices (Sprint 14) and pricelists with their rules (Sprint 17)
    // are shared too.
    assert_eq!(
        audit::SHARED_RECORD_TYPES,
        [
            "product",
            "category",
            "unit",
            "partner",
            "supplier_price",
            "pricelist",
            "pricelist_item"
        ]
    );
}

#[laravel::test]
async fn a_companys_purchase_unit_is_labelled_as_its_own(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let pack = create!(app::models::Unit::factory() {
        name: "Box of 100",
        factor: laravel::numeric::Decimal::from(100),
    })
    .await?;

    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&ana)
        .json(json!({ "purchase_unit_id": pack.id }))
        .await
        .assert_redirect();

    let settings = app::models::CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("a settings row");
    let logs = entries("product_settings", settings.id).await?;
    assert_eq!(
        logs[0].changes.0,
        vec![change("Purchase unit (this company)", None, Some("Box of 100"))]
    );

    Ok(())
}

#[laravel::test]
async fn renaming_a_beta_product_from_alpha_writes_one_entry_owned_by_beta(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@catalog.test").await?;
    let gamma = gamma().await?;
    let gia = manager_of(&gamma, "Gia Gamma", "gia@catalog.test").await?;
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;
    let before = entries("product", bolt.id).await?.len();

    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&ana)
        .json(form(&bolt, "Hex bolt M8 zinc"))
        .await
        .assert_redirect();

    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), before + 1, "one entry, never a copy per company");
    let entry = &logs[before];
    assert_eq!(entry.company_id, Some(s.alpha.id), "made in Alpha");
    assert_eq!(entry.owner_company_id, Some(s.beta.id), "listed in the owner's log too");
    assert_eq!(
        entry.changes.0,
        vec![change("Name", Some("Hex bolt M8"), Some("Hex bolt M8 zinc"))]
    );

    for (company, user) in [(&s.alpha, &ana), (&s.beta, &ben), (&gamma, &gia)] {
        let history = page_history(&app, user, format!("/{}/products/{}", company.code, bolt.id)).await;
        let rename = history
            .iter()
            .find(|row| row["id"] == entry.id)
            .unwrap_or_else(|| panic!("the rename shows on {}'s product page", company.name));
        assert_eq!(rename["userName"], "Ana Reyes");
    }

    Ok(())
}

#[laravel::test]
async fn the_owner_of_an_entry_is_the_products_owner_after_the_save(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let before = entries("product", bolt.id).await?.len();

    audit::transaction(async || {
        update!(bolt { owner_company: &s.beta }).await?;
        Ok(())
    })
    .await?;

    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), before + 1);
    assert_eq!(logs[before].owner_company_id, Some(s.beta.id));
    assert_eq!(
        logs[before].changes.0,
        vec![change("Owner", Some("Alpha"), Some("Beta"))]
    );

    Ok(())
}

#[laravel::test]
async fn the_shared_price_is_logged_with_its_currency(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let before = entries("product", bolt.id).await?.len();

    let mut priced = form(&bolt, "Hex bolt M8");
    priced["sale_price"] = json!("12.5");
    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&ana)
        .json(priced)
        .await
        .assert_redirect();

    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), before + 1);
    assert_eq!(
        logs[before].changes.0,
        vec![change("Sale price (all companies)", None, Some("PHP 12.50"))]
    );

    // The same amount saved from a company in another currency is another price.
    let mut bolt = Product::find_or_fail(bolt.id).await?;
    audit::transaction(async || {
        update!(bolt {
            price_currency: Some("USD")
        })
        .await?;
        Ok(())
    })
    .await?;
    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), before + 2, "a change of currency alone is logged");
    assert_eq!(
        logs[before + 1].changes.0,
        vec![change(
            "Sale price (all companies)",
            Some("PHP 12.50"),
            Some("USD 12.50")
        )]
    );

    // Saving the same price at another scale changes nothing people read.
    audit::transaction(async || {
        update!(bolt {
            sale_price: Some("12.5000".parse::<Decimal>().unwrap())
        })
        .await?;
        Ok(())
    })
    .await?;
    assert_eq!(entries("product", bolt.id).await?.len(), before + 2);

    Ok(())
}

#[laravel::test]
async fn betas_price_here_is_logged_in_beta_only(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@catalog.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.put(format!("/beta/products/{}/settings", bolt.id))
        .acting_as(&ben)
        .json(json!({ "sale_price": "13" }))
        .await
        .assert_redirect();

    let settings = app::models::CompanyProduct::for_company(s.beta.id, bolt.id)
        .await?
        .expect("the first save creates the row");
    let logs = entries("product_settings", settings.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].company_id, Some(s.beta.id));
    assert_eq!(
        logs[0].owner_company_id, None,
        "settings have no owner, even on Alpha's product"
    );
    assert_eq!(logs[0].changes.0, vec![change("Sale price here", None, Some("13.00"))]);

    let alpha_history = page_history(&app, &ana, format!("/alpha/products/{}", bolt.id)).await;
    assert!(
        alpha_history.iter().all(|row| row["id"] != logs[0].id),
        "Beta's price here never shows in Alpha"
    );

    Ok(())
}

#[laravel::test]
async fn a_category_rename_has_no_owner(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let hardware = create!(Category::factory() { name: "Hardware" }).await?;

    app.put(format!("/alpha/categories/{}", hardware.id))
        .acting_as(&ana)
        .json(json!({ "name": "Hardware & tools", "parent_id": null }))
        .await
        .assert_redirect();

    let logs = entries("category", hardware.id).await?;
    let rename = logs.last().expect("the rename is logged");
    assert_eq!(rename.company_id, Some(s.alpha.id));
    assert_eq!(rename.owner_company_id, None, "only the editing company's log lists it");
    assert_eq!(
        rename.changes.0,
        vec![change("Name", Some("Hardware"), Some("Hardware & tools"))]
    );

    Ok(())
}

/// The product routes opt out of scoped bindings (products are shared), so company membership
/// is still the guard: an Alpha-only user can't reach any product through Beta's URLs.
#[laravel::test]
async fn an_alpha_only_user_still_cannot_reach_beta_product_urls(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let betas = product(&s.beta, "Hex bolt M8", "HB-M8").await?;
    let alphas = product(&s.alpha, "Hex nut M8", "HN-M8").await?;

    for bolt in [&betas, &alphas] {
        app.get(format!("/beta/products/{}", bolt.id))
            .acting_as(&s.alpha_user)
            .await
            .assert_forbidden();
        app.put(format!("/beta/products/{}/settings", bolt.id))
            .acting_as(&s.alpha_user)
            .json(json!({ "sale_price": "1" }))
            .await
            .assert_forbidden();
        // Alpha opens both, whoever owns them.
        app.get(format!("/alpha/products/{}", bolt.id))
            .acting_as(&s.alpha_user)
            .await
            .assert_ok();
    }
    app.get("/alpha/products/999999")
        .acting_as(&s.alpha_user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_crafted_owner_from_a_catalog_editor_writes_no_history(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@review.test").await?;
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;
    let before = AuditLog::query().count().await?;

    // Alpha "takes" Beta's product: the field is dropped, so the save is a no-op.
    let saved = save_product(&app, &ana, "alpha", &bolt, json!({ "owner_company_id": s.alpha.id })).await?;
    assert_eq!(saved.owner_company_id, s.beta.id);
    assert_eq!(AuditLog::query().count().await?, before);

    Ok(())
}

#[laravel::test]
async fn the_shared_price_shows_with_its_currency_on_every_companys_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@review.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@review.test").await?;
    use_currency(&s.beta, "USD").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    save_product(&app, &ana, "alpha", &bolt, json!({ "sale_price": "7" })).await?;

    for (code, user) in [("alpha", &ana), ("beta", &ben)] {
        let url = format!("/{code}/products/{}", bolt.id);
        app.get(&url)
            .acting_as(user)
            .await
            .assert_inertia()
            .equals("product.salePrice", "7.0000")
            .equals("product.priceCurrency", "PHP");
        let history = page_history(&app, user, url).await;
        let priced = history
            .iter()
            .find(|row| row["changes"][0]["field"] == Product::SHARED_SALE_PRICE)
            .unwrap_or_else(|| panic!("{code} shows the price change"));
        assert_eq!(priced["changes"][0]["new"], "PHP 7.00");
        assert_eq!(priced["userName"], "Ana Reyes");
    }

    Ok(())
}

/// A stale page can relabel only the currency: Ben's page loaded PHP 10, Alpha changed it to
/// PHP 11, and Ben typed 11 meaning USD. The amount stays, so the entry comes from the currency
/// alone.
#[laravel::test]
async fn a_stale_page_typing_the_stored_amount_logs_the_new_currency(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@catalog.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@catalog.test").await?;
    use_currency(&s.beta, "USD").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let opened = save_product(&app, &ana, "alpha", &bolt, json!({ "sale_price": "10" })).await?;
    save_product(&app, &ana, "alpha", &opened, json!({ "sale_price": "11" })).await?;
    let before = entries("product", bolt.id).await?.len();

    let saved = save_product(
        &app,
        &ben,
        "beta",
        &opened,
        json!({ "sale_price": "11", "sale_price_loaded": "10.0000" }),
    )
    .await?;
    assert_eq!(saved.sale_price, Some("11".parse::<Decimal>()?));
    assert_eq!(saved.price_currency.as_deref(), Some("USD"));

    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), before + 1, "the new currency is logged");
    assert_eq!(logs[before].company_id, Some(s.beta.id));
    assert_eq!(
        logs[before].changes.0,
        vec![change(Product::SHARED_SALE_PRICE, Some("PHP 11.00"), Some("USD 11.00"))]
    );

    Ok(())
}

#[laravel::test]
async fn shared_prices_show_at_least_two_decimals_in_history(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@review.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    app.post("/alpha/products")
        .acting_as(&ana)
        .json(edit_form(&bolt, json!({ "name": "Hex bolt M10", "sale_price": "395" })))
        .await
        .assert_redirect();
    let created = Product::query()
        .filter(Product::name.eq("Hex bolt M10"))
        .first()
        .await?
        .expect("the new product");
    save_product(&app, &ana, "alpha", &created, json!({ "sale_price": "60.755" })).await?;

    let history = page_history(&app, &ana, format!("/alpha/products/{}", created.id)).await;
    let prices: Vec<(Value, Value)> = history
        .iter()
        .flat_map(|row| row["changes"].as_array().cloned().unwrap_or_default())
        .filter(|change| change["field"] == Product::SHARED_SALE_PRICE)
        .map(|change| (change["old"].clone(), change["new"].clone()))
        .collect();
    assert!(
        prices.contains(&(Value::Null, json!("PHP 395.00"))),
        "at least 2 decimals: {prices:?}"
    );
    assert!(
        prices.contains(&(json!("PHP 395.00"), json!("PHP 60.755"))),
        "more only when they matter: {prices:?}"
    );

    Ok(())
}

/// A price that reaches History without its currency (a save that didn't load it) reads the same
/// way: at least 2 decimals, more only when they matter.
#[laravel::test]
async fn a_shared_price_without_its_currency_reads_like_the_others(_app: Application) -> laravel::Result<()> {
    let format = Format::new(TimeZone::UTC);
    let shown = async |amount: &str| -> laravel::Result<Option<String>> {
        let value = DbValue::Decimal(Some(Cow::Owned(amount.parse::<Decimal>()?)));
        <Product as Audited>::display("sale_price", &value, &format).await
    };
    assert_eq!(shown("395.0000").await?.as_deref(), Some("395.00"));
    assert_eq!(shown("60.7550").await?.as_deref(), Some("60.755"));
    assert_eq!(shown("0.1235").await?.as_deref(), Some("0.1235"));

    Ok(())
}
