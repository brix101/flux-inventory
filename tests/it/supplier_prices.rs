//! Sprint 14 slice 3: supplier prices on the product page's Purchase tab (shared by every company,
//! owned by the company that added them), and the product page's Purchased button.

use crate::support::{
    TwoCompanies, assert_cannot_reach, customer, entries, gamma, join, manager_of, member_in, po_line, product,
    purchase_order, put_in_groups, set_po_state, supplier, supplier_price, two_companies,
};
use app::audit;
use app::models::{Company, CompanyPartner, Partner, PoState, Product, ProductType, SupplierPrice, Unit, User};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Two companies, Acme Supply (a supplier owned by Alpha), a Hex bolt M8 counted in pcs, a "Box of
/// 100" unit, and a buyer in each company (Purchase: User, which edits suppliers).
struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
    box_of_100: Unit,
    alpha_buyer: User,
    beta_buyer: User,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let alpha_buyer = member_in(&s.alpha, "Ada Buyer", "ada@prices.test", &["purchase_user"]).await?;
    let beta_buyer = member_in(&s.beta, "Bo Buyer", "bo@prices.test", &["purchase_user"]).await?;
    Ok(Setup {
        s,
        acme,
        bolt,
        box_of_100,
        alpha_buyer,
        beta_buyer,
    })
}

fn url(code: &str, product: &Product) -> String {
    format!("/{code}/products/{}/supplier-prices", product.id)
}

fn price_url(code: &str, price: &SupplierPrice) -> String {
    format!("/{code}/products/{}/supplier-prices/{}", price.product_id, price.id)
}

fn form(supplier: &Partner, price: &str, currency: &str) -> Value {
    json!({
        "supplier_id": supplier.id,
        "supplier_code": null,
        "unit_id": null,
        "price": price,
        "currency": currency,
        "min_quantity": null,
        "lead_time_days": null,
    })
}

fn with(mut form: Value, changes: Value) -> Value {
    for (key, value) in changes.as_object().expect("an object") {
        form[key] = value.clone();
    }
    form
}

async fn prices_of(product: &Product) -> laravel::Result<Vec<SupplierPrice>> {
    SupplierPrice::query()
        .filter(SupplierPrice::product_id.eq(product.id))
        .order_by(SupplierPrice::id)
        .get()
        .await
}

/// The product page's `supplierPrices` prop (deferred), or `None` when it's left out.
async fn tab_rows(app: &Application, user: &User, code: &str, product: &Product) -> Option<Vec<Value>> {
    let response = app
        .get(format!("/{code}/products/{}", product.id))
        .acting_as(user)
        .await;
    let page = response.assert_ok().assert_inertia();
    let page = page.load_deferred_props().await;
    page.prop("supplierPrices")
        .map(|rows| rows.as_array().cloned().expect("a list"))
}

#[laravel::test]
async fn a_price_added_in_alpha_shows_in_beta_owned_by_alpha(app: Application) -> laravel::Result<()> {
    let Setup {
        s: _s,
        acme,
        bolt,
        box_of_100,
        alpha_buyer,
        beta_buyer,
    } = setup().await?;

    app.post(url("alpha", &bolt))
        .acting_as(&alpha_buyer)
        .json(with(
            form(&acme, "250.1234", "PHP"),
            json!({
                "supplier_code": "AC-M8",
                "unit_id": box_of_100.id,
                "min_quantity": "10.5",
                "lead_time_days": 7,
            }),
        ))
        .await
        .assert_redirect();

    let rows = tab_rows(&app, &beta_buyer, "beta", &bolt)
        .await
        .expect("the tab's rows");
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["supplier"]["name"], "Acme Supply");
    assert_eq!(row["supplierCode"], "AC-M8");
    assert_eq!(row["unitId"], box_of_100.id);
    assert_eq!(row["unitName"], "Box of 100");
    assert_eq!(row["price"], "250.1234");
    assert_eq!(row["currency"], "PHP");
    assert_eq!(row["minQuantity"], "10.500");
    assert_eq!(row["leadTimeDays"], 7);
    assert_eq!(row["ownerCompany"]["name"], "Alpha");
    assert_eq!(row["usedBy"], json!([]));

    let saved = &prices_of(&bolt).await?[0];
    assert_eq!(saved.unit_category_id, bolt.unit_category_id);
    Ok(())
}

#[laravel::test]
async fn the_unit_defaults_to_the_products_purchase_unit(app: Application) -> laravel::Result<()> {
    let Setup {
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;

    app.post(url("alpha", &bolt))
        .acting_as(&alpha_buyer)
        .json(form(&acme, "12.5", "php"))
        .await
        .assert_redirect();

    let saved = &prices_of(&bolt).await?[0];
    assert_eq!(saved.unit_id, bolt.purchase_unit_id);
    assert_eq!(saved.currency, "PHP", "the code is uppercased");
    assert_eq!(saved.price.to_string(), "12.5000");
    assert_eq!(saved.owner_company_id, bolt.owner_company_id);
    Ok(())
}

#[laravel::test]
async fn editing_from_beta_logs_once_in_beta_and_alpha_and_never_in_a_third(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        beta_buyer,
        ..
    } = setup().await?;
    let gamma = gamma().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let before = entries(SupplierPrice::RECORD_TYPE, price.id).await?.len();

    app.put(price_url("beta", &price))
        .acting_as(&beta_buyer)
        .json(form(&acme, "13", "PHP"))
        .await
        .assert_redirect();

    let logged = entries(SupplierPrice::RECORD_TYPE, price.id).await?;
    assert_eq!(logged.len(), before + 1, "one entry for the edit");
    let entry = logged.last().unwrap();
    assert_eq!(entry.event, "updated");
    assert_eq!(entry.company_id, Some(s.beta.id));
    assert_eq!(entry.owner_company_id, Some(s.alpha.id));

    let ana = audit_admin(&s.alpha, "Ana Admin", "ana@prices.test").await?;
    let ben = audit_admin(&s.beta, "Ben Admin", "ben@prices.test").await?;
    let gus = audit_admin(&gamma, "Gus Admin", "gus@prices.test").await?;
    let edits = async |user: &User, code: &str| -> usize {
        let page = app
            .get(format!("/{code}/settings/audit?record_type=supplier_price"))
            .acting_as(user)
            .await;
        let page = page.assert_ok().assert_inertia();
        page.prop("entries.data")
            .and_then(Value::as_array)
            .expect("rows")
            .iter()
            .filter(|row| row["recordType"] == "supplier_price" && row["event"] == "updated")
            .count()
    };
    assert_eq!(edits(&ben, "beta").await, 1, "made in Beta");
    assert_eq!(edits(&ana, "alpha").await, 1, "owned by Alpha");
    assert_eq!(edits(&gus, "gamma").await, 0, "neither made nor owned by Gamma");

    // The product page shows it in every company, with the price and its currency.
    let history = crate::support::page_history(&app, &ana, format!("/alpha/products/{}", bolt.id)).await;
    let shown = history
        .iter()
        .find(|entry| entry["recordType"] == "supplier_price" && entry["event"] == "updated")
        .expect("the edit on the product's History");
    assert!(shown.to_string().contains("PHP 13.00"), "{shown}");
    Ok(())
}

async fn audit_admin(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    let user = manager_of(company, name, email).await?;
    put_in_groups(company, &user, &["purchase_user"]).await?;
    Ok(user)
}

#[laravel::test]
async fn the_tab_needs_suppliers_view_and_changes_need_suppliers_edit(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let stocker = member_in(&s.alpha, "Ivy Inventory", "ivy@prices.test", &["inventory_manager"]).await?;
    let viewer = member_in(&s.alpha, "Val Viewer", "val@prices.test", &["viewer"]).await?;

    assert!(
        tab_rows(&app, &stocker, "alpha", &bolt).await.is_none(),
        "no suppliers:view"
    );
    let rows = tab_rows(&app, &viewer, "alpha", &bolt).await.expect("suppliers:view");
    assert_eq!(rows.len(), 1);

    for user in [&stocker, &viewer] {
        app.post(url("alpha", &bolt))
            .acting_as(user)
            .json(form(&acme, "1", "USD"))
            .await
            .assert_forbidden();
        app.put(price_url("alpha", &price))
            .acting_as(user)
            .json(form(&acme, "2", "PHP"))
            .await
            .assert_forbidden();
        app.delete(price_url("alpha", &price))
            .acting_as(user)
            .json(json!({}))
            .await
            .assert_forbidden();
    }
    let kept = prices_of(&bolt).await?;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].price.to_string(), "12.5000");
    Ok(())
}

#[laravel::test]
async fn another_companys_routes_and_another_products_price_are_out_of_reach(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;

    // Alpha's buyer isn't a member of Beta.
    assert_cannot_reach(&app, &alpha_buyer, &format!("/beta/products/{}", bolt.id)).await;
    let refused = |status: u16| status == 403 || status == 404;
    let status = app
        .post(url("beta", &bolt))
        .acting_as(&alpha_buyer)
        .json(form(&acme, "1", "USD"))
        .await
        .status()
        .as_u16();
    assert!(refused(status), "{status}");
    let status = app
        .put(price_url("beta", &price))
        .acting_as(&alpha_buyer)
        .json(form(&acme, "2", "PHP"))
        .await
        .status()
        .as_u16();
    assert!(refused(status), "{status}");
    let status = app
        .delete(price_url("beta", &price))
        .acting_as(&alpha_buyer)
        .json(json!({}))
        .await
        .status()
        .as_u16();
    assert!(refused(status), "{status}");

    // A price of another product, under this product's URL.
    let wrong = format!("/alpha/products/{}/supplier-prices/{}", nut.id, price.id);
    app.put(&wrong)
        .acting_as(&alpha_buyer)
        .json(form(&acme, "2", "PHP"))
        .await
        .assert_not_found();
    app.delete(&wrong)
        .acting_as(&alpha_buyer)
        .json(json!({}))
        .await
        .assert_not_found();

    let kept = prices_of(&bolt).await?;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].price.to_string(), "12.5000");
    Ok(())
}

#[laravel::test]
async fn one_price_per_supplier_product_and_currency(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        beta_buyer,
        ..
    } = setup().await?;
    supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;

    app.post(url("beta", &bolt))
        .acting_as(&beta_buyer)
        .json(form(&acme, "13", "PHP"))
        .await
        .assert_invalid(&["currency"]);
    app.post(url("alpha", &bolt))
        .acting_as(&alpha_buyer)
        .json(form(&acme, "0.25", "USD"))
        .await
        .assert_redirect();

    let saved = prices_of(&bolt).await?;
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[1].currency, "USD");

    // Editing the USD one into PHP clashes too.
    app.put(price_url("alpha", &saved[1]))
        .acting_as(&alpha_buyer)
        .json(form(&acme, "0.25", "PHP"))
        .await
        .assert_invalid(&["currency"]);
    Ok(())
}

#[laravel::test]
async fn bad_values_are_refused(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let kilogram = Unit::query()
        .filter(Unit::unit_category_id.ne(bolt.unit_category_id))
        .first_or_fail()
        .await?;
    let buyer_only = customer(&s.alpha, "Carla Customer").await?;

    let refused = async |body: Value, field: &str| {
        app.post(url("alpha", &bolt))
            .acting_as(&alpha_buyer)
            .json(body)
            .await
            .assert_invalid(&[field]);
    };
    let base = form(&acme, "12.5", "PHP");
    refused(with(base.clone(), json!({ "unit_id": kilogram.id })), "unit_id").await;
    refused(with(base.clone(), json!({ "unit_id": 999_999 })), "unit_id").await;
    refused(form(&buyer_only, "12.5", "PHP"), "supplier_id").await;
    refused(with(base.clone(), json!({ "supplier_id": 999_999 })), "supplier_id").await;
    refused(with(base.clone(), json!({ "price": "-1" })), "price").await;
    refused(with(base.clone(), json!({ "price": "1.12345" })), "price").await;
    refused(with(base.clone(), json!({ "price": "10000000000" })), "price").await;
    refused(with(base.clone(), json!({ "price": null })), "price").await;
    refused(with(base.clone(), json!({ "lead_time_days": 366 })), "lead_time_days").await;
    refused(with(base.clone(), json!({ "lead_time_days": -1 })), "lead_time_days").await;
    refused(with(base.clone(), json!({ "min_quantity": "0" })), "min_quantity").await;
    refused(with(base.clone(), json!({ "min_quantity": "1.2345" })), "min_quantity").await;
    refused(
        with(base.clone(), json!({ "supplier_code": "x".repeat(65) })),
        "supplier_code",
    )
    .await;
    refused(with(base.clone(), json!({ "currency": "XYZ" })), "currency").await;
    refused(with(base.clone(), json!({ "currency": "PH" })), "currency").await;
    refused(with(base.clone(), json!({ "currency": null })), "currency").await;

    assert!(prices_of(&bolt).await?.is_empty());

    // The limits themselves pass.
    app.post(url("alpha", &bolt))
        .acting_as(&alpha_buyer)
        .json(with(
            base,
            json!({ "lead_time_days": 365, "price": "0", "min_quantity": "0.001", "supplier_code": "x".repeat(64) }),
        ))
        .await
        .assert_redirect();
    Ok(())
}

#[laravel::test]
async fn archived_or_hidden_suppliers_are_refused_but_kept_on_an_existing_price(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let mut archived = supplier(&s.alpha, "Old Supply").await?;
    audit::transaction(async || update!(archived { active: false }).await).await?;
    let hidden = supplier(&s.beta, "Beta Local").await?;
    audit::transaction(async || {
        create!(CompanyPartner {
            company_id: s.alpha.id,
            partner_id: hidden.id,
            active: false,
        })
        .await
    })
    .await?;

    for partner in [&archived, &hidden] {
        app.post(url("alpha", &bolt))
            .acting_as(&alpha_buyer)
            .json(form(partner, "1", "PHP"))
            .await
            .assert_invalid(&["supplier_id"]);
    }

    // A price whose supplier was archived later still saves, but can't switch to another one.
    let mut price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let mut acme = acme;
    audit::transaction(async || update!(acme { active: false }).await).await?;
    app.put(price_url("alpha", &price))
        .acting_as(&alpha_buyer)
        .json(form(&acme, "14", "PHP"))
        .await
        .assert_redirect();
    price = SupplierPrice::find_or_fail(price.id).await?;
    assert_eq!(price.price.to_string(), "14.0000");
    app.put(price_url("alpha", &price))
        .acting_as(&alpha_buyer)
        .json(form(&hidden, "14", "PHP"))
        .await
        .assert_invalid(&["supplier_id"]);

    // Archived and hidden-here suppliers aren't offered by the picker.
    let response = app
        .get("/alpha/contacts/search?role=supplier")
        .acting_as(&alpha_buyer)
        .header("accept", "application/json")
        .await;
    let offered = response.json();
    let names: Vec<&str> = offered
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|option| option["label"].as_str())
        .collect();
    assert!(
        !names.contains(&"Old Supply") && !names.contains(&"Beta Local"),
        "{names:?}"
    );
    Ok(())
}

#[laravel::test]
async fn only_a_super_admin_changes_the_owner(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        beta_buyer,
        ..
    } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;

    app.put(price_url("beta", &price))
        .acting_as(&beta_buyer)
        .json(with(
            form(&acme, "12.5", "PHP"),
            json!({ "owner_company_id": s.beta.id }),
        ))
        .await
        .assert_redirect();
    assert_eq!(
        SupplierPrice::find_or_fail(price.id).await?.owner_company_id,
        s.alpha.id
    );

    // A new price is owned by the company it was added in, whatever is sent.
    app.post(url("beta", &bolt))
        .acting_as(&beta_buyer)
        .json(with(form(&acme, "1", "USD"), json!({ "owner_company_id": s.alpha.id })))
        .await
        .assert_redirect();
    assert_eq!(prices_of(&bolt).await?[1].owner_company_id, s.beta.id);

    let admin = create!(User::factory() { name: "Sam Super", email: "sam@prices.test", is_super_admin: true }).await?;
    join(&s.alpha, &admin).await?;
    app.put(price_url("alpha", &price))
        .acting_as(&admin)
        .json(with(
            form(&acme, "12.5", "PHP"),
            json!({ "owner_company_id": s.beta.id }),
        ))
        .await
        .assert_redirect();
    assert_eq!(SupplierPrice::find_or_fail(price.id).await?.owner_company_id, s.beta.id);
    Ok(())
}

#[laravel::test]
async fn remove_deletes_the_row_and_logs_it(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        beta_buyer,
        ..
    } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    // A PO line keeps its own copy.
    let order = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "12.5")]).await?;

    app.delete(price_url("beta", &price))
        .acting_as(&beta_buyer)
        .json(json!({}))
        .await
        .assert_redirect();

    assert!(SupplierPrice::find(price.id).await?.is_none());
    let deleted = entries(SupplierPrice::RECORD_TYPE, price.id).await?;
    let entry = deleted.last().unwrap();
    assert_eq!(entry.event, "deleted");
    assert_eq!(entry.company_id, Some(s.beta.id));
    assert_eq!(entry.owner_company_id, Some(s.alpha.id));
    assert!(app::models::PurchaseOrder::find(order.id).await?.is_some());
    Ok(())
}

#[laravel::test]
async fn used_by_lists_companies_with_a_po_line_for_it_from_that_supplier(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let other_supplier = supplier(&s.alpha, "Zeta Parts").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    supplier_price(&s.alpha, &other_supplier, &bolt, "11", "PHP").await?;

    let used_by = async || -> Vec<(String, Vec<String>)> {
        tab_rows(&app, &alpha_buyer, "alpha", &bolt)
            .await
            .expect("rows")
            .iter()
            .map(|row| {
                let names = row["usedBy"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|company| company["name"].as_str().unwrap().to_owned())
                    .collect();
                (row["supplier"]["name"].as_str().unwrap().to_owned(), names)
            })
            .collect()
    };
    // Alpha's own POs and Beta's PO of another product from Acme don't count.
    purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&nut, "1", "2")]).await?;
    assert_eq!(
        used_by().await,
        [("Acme Supply".to_owned(), vec![]), ("Zeta Parts".to_owned(), vec![])]
    );

    purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "2")]).await?;
    assert_eq!(
        used_by().await,
        [
            ("Acme Supply".to_owned(), vec!["Beta".to_owned()]),
            ("Zeta Parts".to_owned(), vec![])
        ]
    );
    Ok(())
}

#[laravel::test]
async fn a_unit_used_only_by_a_supplier_price_is_in_use(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
        alpha_buyer,
        ..
    } = setup().await?;
    app.post(url("alpha", &bolt))
        .acting_as(&alpha_buyer)
        .json(with(form(&acme, "250", "PHP"), json!({ "unit_id": box_of_100.id })))
        .await
        .assert_redirect();

    let admin = manager_of(&s.alpha, "Ada Admin", "ada-admin@prices.test").await?;
    let response = app
        .get(format!("/alpha/units/{}", box_of_100.id))
        .acting_as(&admin)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("inUse"), Some(&json!(true)));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The Purchased button
// ---------------------------------------------------------------------------------------------

/// The product page's `stock` prop.
async fn summary(app: &Application, user: &User, product: &Product) -> Option<Value> {
    let response = app.get(format!("/alpha/products/{}", product.id)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("stock").cloned()
}

#[laravel::test]
async fn purchased_counts_approved_pos_in_stock_units(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
        alpha_buyer,
        ..
    } = setup().await?;
    let boxes = |quantity| po_line(&bolt, quantity, "250").in_unit(box_of_100.id);
    let approved = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![boxes("5"), po_line(&bolt, "30", "3")],
    )
    .await?;
    set_po_state(&approved, PoState::Approved).await?;
    purchase_order(&s.alpha, &acme, &s.alpha_user, vec![boxes("7")]).await?; // a draft
    let cancelled = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![boxes("11")]).await?;
    set_po_state(&cancelled, PoState::Approved).await?;
    set_po_state(&cancelled, PoState::Cancelled).await?;
    let waiting = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![boxes("2")]).await?;
    set_po_state(&waiting, PoState::ToApprove).await?;
    let beta = purchase_order(&s.beta, &acme, &s.beta_user, vec![boxes("13")]).await?;
    set_po_state(&beta, PoState::Approved).await?;

    // Purchase: User sees no stock lists, only Purchased.
    let stock = summary(&app, &alpha_buyer, &bolt).await.expect("a summary");
    assert_eq!(stock["purchased"], "530.000");
    assert_eq!(stock["unit"], "pcs");
    assert!(
        stock.get("onHand").is_none() && stock.get("forecast").is_none(),
        "{stock}"
    );
    Ok(())
}

#[laravel::test]
async fn purchased_needs_purchase_orders_view_and_never_shows_on_a_service(app: Application) -> laravel::Result<()> {
    let Setup {
        s, bolt, alpha_buyer, ..
    } = setup().await?;
    // Stock without purchase-orders:view (Inventory: User holds it since Sprint 15, so deny it).
    let stocker = member_in(&s.alpha, "Ivy Inventory", "ivy@prices.test", &["inventory_user"]).await?;
    audit::transaction(async || {
        laravel::model::create!(app::models::PermissionOverride {
            company_id: s.alpha.id,
            user_id: stocker.id,
            permission: app::access::Permission::PurchaseOrdersView.name(),
            granted: false,
        })
        .await
    })
    .await?;
    let nobody = member_in(&s.alpha, "Sal Sales", "sal@prices.test", &["sales_own"]).await?;

    let stock = summary(&app, &stocker, &bolt).await.expect("on hand and forecast");
    assert!(stock.get("purchased").is_none(), "{stock}");
    assert!(summary(&app, &nobody, &bolt).await.is_none());
    let zero = summary(&app, &alpha_buyer, &bolt).await.expect("purchased");
    assert_eq!(zero["purchased"], "0.000");

    let mut delivery = product(&s.alpha, "Delivery", "SVC-DEL").await?;
    audit::transaction(async || {
        update!(delivery {
            product_type: ProductType::Service
        })
        .await
    })
    .await?;
    let other = member_in(&s.alpha, "Ola Buyer", "ola@prices.test", &["purchase_user"]).await?;
    assert!(summary(&app, &other, &delivery).await.is_none());
    Ok(())
}
