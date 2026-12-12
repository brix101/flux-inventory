//! Sprint 8 Part D, tester's edge cases: margin rounding and limits, the On hand and Forecast
//! buttons per permission, the stock locks around other changes, and the product page's History
//! without stock moves (limit, order, other record types).

use std::collections::BTreeMap;

use crate::support::{
    TwoCompanies, edit_form, join, location, main_location, main_warehouse, page_history, product, put_in_groups,
    receive, save_product, set_price_here, two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::models::{AuditLog, CompanyProduct, Product, ProductType, StockLevel, Unit, UnitCategory, User};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

async fn companies() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager"]).await?;
    Ok(s)
}

/// A new member of Alpha in these groups, with these overrides on top.
async fn alpha_member(
    s: &TwoCompanies,
    email: &str,
    groups: &[&str],
    overrides: &[(Permission, bool)],
) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Edge Tester", email: email }).await?;
    join(&s.alpha, &user).await?;
    put_in_groups(&s.alpha, &user, groups).await?;
    if !overrides.is_empty() {
        let overrides: BTreeMap<Permission, bool> = overrides.iter().copied().collect();
        audit::transaction(async || access::set_overrides(&s.alpha, &user, &overrides).await).await?;
    }
    Ok(user)
}

fn settings_form(changes: Value) -> Value {
    let mut form = json!({ "average_cost": null, "sale_price": null, "reorder_level": null, "purchase_unit_id": null });
    for (key, value) in changes.as_object().expect("an object") {
        form[key] = value.clone();
    }
    form
}

fn alpha_page(product: &Product) -> String {
    format!("/alpha/products/{}", product.id)
}

fn settings_url(code: &str, product: &Product) -> String {
    format!("/{code}/products/{}/settings", product.id)
}

async fn product_entries(product: &Product) -> laravel::Result<usize> {
    Ok(AuditLog::query()
        .filter(AuditLog::subject_type.eq("product") & AuditLog::subject_id.eq(product.id))
        .get()
        .await?
        .len())
}

// --- Margin -------------------------------------------------------------------------------

#[laravel::test]
async fn margin_rounding_and_limits(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let stock = main_location(&s.alpha).await?;
    // (price here, received cost, amount, percent)
    let cases = [
        // 0.02 of 8 is exactly 0.25%: half up gives 0.3 (half even would give 0.2).
        ("8", "7.98", "0.0200", "0.3"),
        // Negative halves round away from zero.
        ("8", "8.02", "-0.0200", "-0.3"),
        // 0.35% rounds up, 0.45% too (half even would keep 0.4).
        ("20", "19.93", "0.0700", "0.4"),
        ("20", "19.91", "0.0900", "0.5"),
        // A third of the price.
        ("3", "2", "1.0000", "33.3"),
        ("3", "1.0001", "1.9999", "66.7"),
        // Tiny prices.
        ("0.0001", "0.0001", "0.0000", "0.0"),
        ("0.0001", "0.0002", "-0.0001", "-100.0"),
        ("0.0003", "0.0001", "0.0002", "66.7"),
        // The largest price and a tiny cost.
        ("9999999999", "0.0001", "9999999998.9999", "100.0"),
        // A cost many times the price.
        ("1", "250", "-249.0000", "-24900.0"),
    ];
    for (number, (price, cost, amount, percent)) in cases.into_iter().enumerate() {
        let item = product(&s.alpha, &format!("Margin {number}"), &format!("MG-{number}")).await?;
        set_price_here(&app, &s.alpha_user, "alpha", &item, json!(price)).await;
        receive(&s.alpha, &item, &stock, "1", cost).await?;

        let response = app.get(alpha_page(&item)).acting_as(&s.alpha_user).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(
            page.prop("margin"),
            Some(&json!({ "amount": amount, "percent": percent })),
            "price {price}, cost {cost}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn the_price_here_wins_over_a_shared_price_in_another_currency(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let shared = create!(Product::factory() {
        name: "Shared USD", sku: "SH-USD", owner_company: &s.alpha,
        sale_price: Some(d("50")), price_currency: Some("USD"),
    })
    .await?;
    receive(&s.alpha, &shared, &main_location(&s.alpha).await?, "1", "15").await?;

    // No price in PHP: no margin.
    let response = app.get(alpha_page(&shared)).acting_as(&s.alpha_user).await;
    assert_eq!(response.assert_ok().assert_inertia().prop("margin"), Some(&Value::Null));

    set_price_here(&app, &s.alpha_user, "alpha", &shared, json!("20")).await;
    app.get(alpha_page(&shared))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("margin.amount", "5.0000")
        .equals("margin.percent", "25.0");

    Ok(())
}

#[laravel::test]
async fn a_receipt_at_cost_zero_gives_no_margin_but_locks_the_cost(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let free = product(&s.alpha, "Sample", "SMP-1").await?;
    set_price_here(&app, &s.alpha_user, "alpha", &free, json!("10")).await;
    receive(&s.alpha, &free, &main_location(&s.alpha).await?, "2", "0").await?;

    let response = app.get(alpha_page(&free)).acting_as(&s.alpha_user).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("margin"), Some(&Value::Null));
    assert_eq!(page.prop("settings.averageCostLocked"), Some(&json!(true)));

    app.put(settings_url("alpha", &free))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "average_cost": "1", "sale_price": "10" })))
        .await
        .assert_invalid(&["average_cost"]);

    Ok(())
}

// --- On hand and Forecast -----------------------------------------------------------------

/// Alpha holds 10 + 4.25 + 0.75 of the bolt with 3.5 reserved; Beta holds 100 with 40 reserved.
async fn stocked_bolt(s: &TwoCompanies) -> laravel::Result<Product> {
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let warehouse = main_warehouse(&s.alpha).await?;
    let stock = main_location(&s.alpha).await?;
    let shelf_a = location(&s.alpha, &warehouse, "Shelf A").await?;
    let shelf_b = location(&s.alpha, &warehouse, "Shelf B").await?;
    receive(&s.alpha, &bolt, &stock, "10", "1").await?;
    receive(&s.alpha, &bolt, &shelf_a, "4.25", "1").await?;
    receive(&s.alpha, &bolt, &shelf_b, "0.75", "1").await?;
    let beta_stock = main_location(&s.beta).await?;
    receive(&s.beta, &bolt, &beta_stock, "100", "2").await?;

    for (location_id, reserved) in [(stock.id, "3"), (shelf_a.id, "0.5"), (beta_stock.id, "40")] {
        let mut level = StockLevel::query()
            .filter(StockLevel::location_id.eq(location_id) & StockLevel::product_id.eq(bolt.id))
            .first_or_fail()
            .await?;
        audit::transaction(async || {
            update!(level { reserved: d(reserved) }).await?;
            Ok(())
        })
        .await?;
    }
    Ok(bolt)
}

#[laravel::test]
async fn on_hand_and_forecast_across_locations_never_count_beta(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = stocked_bolt(&s).await?;

    // Inventory: Manager views POs through Inventory: User (Sprint 15), so Purchased shows too.
    let response = app.get(alpha_page(&bolt)).acting_as(&s.alpha_user).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("stock"),
        Some(&json!({ "onHand": "15.000", "forecast": "11.500", "purchased": "0.000", "unit": "pcs" }))
    );

    let response = app
        .get(format!("/beta/products/{}", bolt.id))
        .acting_as(&s.beta_user)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("stock"),
        Some(&json!({ "onHand": "100.000", "forecast": "60.000", "purchased": "0.000", "unit": "pcs" }))
    );

    Ok(())
}

#[laravel::test]
async fn each_stock_button_follows_its_own_permission(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = stocked_bolt(&s).await?;

    let levels_only = alpha_member(
        &s,
        "levels@edge.test",
        &["viewer"],
        &[
            (Permission::StockMovementsView, false),
            (Permission::PurchaseOrdersView, false),
        ],
    )
    .await?;
    let response = app.get(alpha_page(&bolt)).acting_as(&levels_only).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("stock"), Some(&json!({ "onHand": "15.000", "unit": "pcs" })));

    let moves_only = alpha_member(
        &s,
        "moves@edge.test",
        &["viewer"],
        &[
            (Permission::StockLevelsView, false),
            (Permission::PurchaseOrdersView, false),
        ],
    )
    .await?;
    let response = app.get(alpha_page(&bolt)).acting_as(&moves_only).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("stock"),
        Some(&json!({ "forecast": "11.500", "unit": "pcs" }))
    );

    let neither = alpha_member(
        &s,
        "neither@edge.test",
        &["viewer"],
        &[
            (Permission::StockLevelsView, false),
            (Permission::StockMovementsView, false),
            (Permission::PurchaseOrdersView, false),
        ],
    )
    .await?;
    app.get(alpha_page(&bolt))
        .acting_as(&neither)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("stock");

    // Purchased (Sprint 14) follows `purchase-orders:view` alone.
    let purchases_only = alpha_member(
        &s,
        "purchases@edge.test",
        &["viewer"],
        &[
            (Permission::StockLevelsView, false),
            (Permission::StockMovementsView, false),
        ],
    )
    .await?;
    let response = app.get(alpha_page(&bolt)).acting_as(&purchases_only).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("stock"),
        Some(&json!({ "purchased": "0.000", "unit": "pcs" }))
    );

    Ok(())
}

#[laravel::test]
async fn a_product_in_another_unit_shows_it(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let flour = create!(Product::factory() {
        name: "Flour", sku: "FL-1", owner_company: &s.alpha,
        unit_category_id: UnitCategory::WEIGHT, stock_unit_id: Unit::KG, purchase_unit_id: Unit::KG,
    })
    .await?;
    receive(&s.alpha, &flour, &main_location(&s.alpha).await?, "12.345", "40").await?;

    app.get(alpha_page(&flour))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("stock.onHand", "12.345")
        .equals("stock.unit", "kg");

    Ok(())
}

// --- Locks --------------------------------------------------------------------------------

#[laravel::test]
async fn moves_only_in_beta_lock_alphas_type_unit_and_unit_category(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let pack = create!(Unit::factory() { name: "Box of 50", factor: Decimal::from(50) }).await?;
    receive(&s.beta, &bolt, &main_location(&s.beta).await?, "5", "1").await?;
    let before = product_entries(&bolt).await?;

    let url = alpha_page(&bolt);
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(edit_form(
            &bolt,
            json!({ "product_type": "service", "stock_unit_id": pack.id, "name": "Renamed in the same save" }),
        ))
        .await
        .assert_invalid(&["product_type", "stock_unit_id"]);
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(edit_form(
            &bolt,
            json!({ "unit_category_id": UnitCategory::WEIGHT, "stock_unit_id": Unit::KG, "purchase_unit_id": Unit::KG }),
        ))
        .await
        .assert_invalid(&["unit_category_id", "stock_unit_id"]);

    let stored = Product::find_or_fail(bolt.id).await?;
    assert_eq!(stored.name, "Hex bolt M8", "a refused save changes nothing");
    assert_eq!(stored.product_type, ProductType::Stocked);
    assert_eq!(stored.stock_unit_id, Unit::PCS);
    assert_eq!(stored.unit_category_id, UnitCategory::COUNT);
    assert_eq!(
        product_entries(&bolt).await?,
        before,
        "a refused save writes no history"
    );

    // The purchase unit, price and the rest still change.
    let saved = save_product(
        &app,
        &s.alpha_user,
        "alpha",
        &bolt,
        json!({ "purchase_unit_id": pack.id, "sale_price": "9.5", "barcode": "4800000000017", "description": "Zinc" }),
    )
    .await?;
    assert_eq!(saved.purchase_unit_id, pack.id);
    assert_eq!(saved.sale_price, Some(d("9.5")));
    assert_eq!(saved.stock_unit_id, Unit::PCS);

    Ok(())
}

#[laravel::test]
async fn an_unchanged_type_and_unit_save_on_a_moved_product_writes_no_history(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "5", "1").await?;
    let before = product_entries(&bolt).await?;

    save_product(&app, &s.alpha_user, "alpha", &bolt, json!({})).await?;
    assert_eq!(product_entries(&bolt).await?, before);

    Ok(())
}

#[laravel::test]
async fn the_cost_lock_compares_amounts_not_text(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "4", "10.5").await?;
    let url = settings_url("alpha", &bolt);
    let before = product_entries(&bolt).await?;

    for same in [json!("10.5"), json!("10.5000"), json!("010.50"), json!(10.5)] {
        app.put(&url)
            .acting_as(&s.alpha_user)
            .json(settings_form(json!({ "average_cost": same })))
            .await
            .assert_redirect();
    }
    // Nothing changed, so nothing is logged.
    assert_eq!(product_entries(&bolt).await?, before);

    for different in [json!("10.5001"), json!("10.4999"), json!("0")] {
        app.put(&url)
            .acting_as(&s.alpha_user)
            .json(settings_form(json!({ "average_cost": different, "sale_price": "99" })))
            .await
            .assert_invalid(&["average_cost"]);
    }
    let row = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("a settings row");
    assert_eq!(row.average_cost, d("10.5"));
    assert_eq!(row.sale_price, None, "a refused save keeps the price too");
    assert_eq!(
        product_entries(&bolt).await?,
        before,
        "a refused save writes no history"
    );

    Ok(())
}

#[laravel::test]
async fn a_save_without_a_cost_keeps_one_a_later_receipt_set(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock, "10", "10").await?;
    // The page loaded at 10.0000; a receipt then moves it to 11.0000.
    receive(&s.alpha, &bolt, &stock, "10", "12").await?;

    app.put(settings_url("alpha", &bolt))
        .acting_as(&s.alpha_user)
        .json(json!({ "sale_price": "15", "reorder_level": "2", "purchase_unit_id": null }))
        .await
        .assert_redirect();
    let row = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("a settings row");
    assert_eq!(row.average_cost, d("11"));
    assert_eq!(row.sale_price, Some(d("15")));

    // The stale cost the page showed is refused rather than written over the new one.
    app.put(settings_url("alpha", &bolt))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "average_cost": "10.0000" })))
        .await
        .assert_invalid(&["average_cost"]);

    Ok(())
}

// --- Breaking it --------------------------------------------------------------------------

#[laravel::test]
async fn a_service_with_old_moves_stays_locked(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let mut item = product(&s.alpha, "Ex stock", "EX-1").await?;
    receive(&s.alpha, &item, &main_location(&s.alpha).await?, "3", "4").await?;
    // Only a direct write can turn it into a Service now.
    audit::transaction(async || {
        update!(item {
            product_type: ProductType::Service
        })
        .await?;
        Ok(())
    })
    .await?;

    let response = app.get(alpha_page(&item)).acting_as(&s.alpha_user).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("stock"), None, "no stock buttons on a Service");
    assert_eq!(page.prop("settings.averageCostLocked"), Some(&json!(true)));

    app.put(alpha_page(&item))
        .acting_as(&s.alpha_user)
        .json(edit_form(&item, json!({ "product_type": "stocked" })))
        .await
        .assert_invalid(&["product_type"]);
    app.put(settings_url("alpha", &item))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "average_cost": "5" })))
        .await
        .assert_invalid(&["average_cost"]);
    app.put(settings_url("alpha", &item))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "reorder_level": "1" })))
        .await
        .assert_invalid(&["reorder_level"]);
    // Other settings still save and the cost stays.
    app.put(settings_url("alpha", &item))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "sale_price": "8" })))
        .await
        .assert_redirect();
    let row = CompanyProduct::for_company(s.alpha.id, item.id)
        .await?
        .expect("a settings row");
    assert_eq!(row.average_cost, d("4"));
    assert_eq!(row.sale_price, Some(d("8")));

    Ok(())
}

#[laravel::test]
async fn archived_and_hidden_products_keep_their_summary_and_locks(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let stock = main_location(&s.alpha).await?;

    let mut archived = product(&s.alpha, "Archived", "AR-1").await?;
    let hidden = product(&s.alpha, "Hidden", "HD-1").await?;
    for item in [&archived, &hidden] {
        set_price_here(&app, &s.alpha_user, "alpha", item, json!("10")).await;
        receive(&s.alpha, item, &stock, "2", "8").await?;
    }
    audit::transaction(async || {
        update!(archived { active: false }).await?;
        Ok(())
    })
    .await?;
    let mut row = CompanyProduct::for_company(s.alpha.id, hidden.id)
        .await?
        .expect("a settings row");
    audit::transaction(async || {
        update!(row { active: false }).await?;
        Ok(())
    })
    .await?;

    for item in [&archived, &hidden] {
        let response = app.get(alpha_page(item)).acting_as(&s.alpha_user).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(page.prop("stock.onHand"), Some(&json!("2.000")), "{}", item.name);
        assert_eq!(page.prop("margin.amount"), Some(&json!("2.0000")), "{}", item.name);
        assert_eq!(
            page.prop("settings.averageCostLocked"),
            Some(&json!(true)),
            "{}",
            item.name
        );

        app.put(alpha_page(item))
            .acting_as(&s.alpha_user)
            .json(edit_form(item, json!({ "product_type": "service" })))
            .await
            .assert_invalid(&["product_type"]);
        app.put(settings_url("alpha", item))
            .acting_as(&s.alpha_user)
            .json(settings_form(json!({ "average_cost": "1" })))
            .await
            .assert_invalid(&["average_cost"]);
    }
    // Saving the hidden product's settings doesn't show it again.
    app.put(settings_url("alpha", &hidden))
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "sale_price": "11" })))
        .await
        .assert_redirect();
    let row = CompanyProduct::for_company(s.alpha.id, hidden.id)
        .await?
        .expect("a settings row");
    assert!(!row.active);

    Ok(())
}

// --- Isolation ----------------------------------------------------------------------------

#[laravel::test]
async fn betas_page_shows_betas_stock_cost_and_margin(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    set_price_here(&app, &s.alpha_user, "alpha", &bolt, json!("12")).await;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "10", "10").await?;
    set_price_here(&app, &s.beta_user, "beta", &bolt, json!("5")).await;

    // Beta has a price but no moves yet: no cost, no margin, nothing locked, no stock.
    let beta_url = format!("/beta/products/{}", bolt.id);
    let response = app.get(&beta_url).acting_as(&s.beta_user).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("margin"), Some(&Value::Null));
    assert_eq!(page.prop("settings.averageCostLocked"), Some(&json!(false)));
    assert_eq!(page.prop("stock.onHand"), Some(&json!("0.000")));

    receive(&s.beta, &bolt, &main_location(&s.beta).await?, "3", "4").await?;
    let response = app.get(&beta_url).acting_as(&s.beta_user).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("stock.onHand"), Some(&json!("3.000")));
    assert_eq!(page.prop("settings.averageCost"), Some(&json!("4.0000")));
    assert_eq!(
        page.prop("margin"),
        Some(&json!({ "amount": "1.0000", "percent": "20.0" }))
    );

    // Alpha's page is unchanged by Beta's receipt.
    let response = app.get(alpha_page(&bolt)).acting_as(&s.alpha_user).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("stock.onHand"), Some(&json!("10.000")));
    assert_eq!(
        page.prop("margin"),
        Some(&json!({ "amount": "2.0000", "percent": "16.7" }))
    );

    // Beta's member can't see or change Alpha's settings of it.
    app.put(settings_url("alpha", &bolt))
        .acting_as(&s.beta_user)
        .json(settings_form(json!({ "sale_price": "1" })))
        .await
        .assert_forbidden();

    Ok(())
}

// --- History ------------------------------------------------------------------------------

fn ids(history: &[Value]) -> Vec<i64> {
    history
        .iter()
        .map(|entry| entry["id"].as_i64().expect("an id"))
        .collect()
}

#[laravel::test]
async fn hidden_moves_dont_use_up_the_history_limit(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock, "1", "1").await?;
    // 205 price changes here, then 40 newer moves in Alpha, and Beta's own moves and prices.
    let mut row = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("a settings row");
    for cents in 1..=205 {
        audit::transaction(async || {
            update!(row {
                sale_price: Some(Decimal::from(cents))
            })
            .await?;
            Ok(())
        })
        .await?;
    }
    for _ in 0..40 {
        receive(&s.alpha, &bolt, &stock, "1", "1").await?;
    }
    receive(&s.beta, &bolt, &main_location(&s.beta).await?, "1", "3").await?;
    set_price_here(&app, &s.beta_user, "beta", &bolt, json!("77")).await;

    let sales = alpha_member(&s, "sales@limit.test", &["sales_own"], &[]).await?;
    let hidden = page_history(&app, &sales, alpha_page(&bolt)).await;
    assert_eq!(hidden.len(), audit::HISTORY_LIMIT as usize);
    assert!(hidden.iter().all(|entry| entry["recordType"] != "stock_move"));

    let inventory = alpha_member(&s, "inventory@limit.test", &["inventory_user"], &[]).await?;
    let shown = page_history(&app, &inventory, alpha_page(&bolt)).await;
    assert_eq!(shown.len(), audit::HISTORY_LIMIT as usize);
    assert_eq!(
        shown.iter().filter(|entry| entry["recordType"] == "stock_move").count(),
        40
    );

    // Same entries, same order: the visible non-move entries lead the hidden list, which goes on
    // with older ones and is newest first.
    let shown_others: Vec<i64> = ids(&shown)
        .into_iter()
        .zip(&shown)
        .filter(|(_, entry)| entry["recordType"] != "stock_move")
        .map(|(id, _)| id)
        .collect();
    let hidden_ids = ids(&hidden);
    assert_eq!(&hidden_ids[..shown_others.len()], &shown_others[..]);
    assert!(hidden_ids.windows(2).all(|pair| pair[0] > pair[1]));

    // Beta's own entries never show in Alpha.
    let beta_entries: Vec<i64> = AuditLog::query()
        .filter(AuditLog::company_id.eq(s.beta.id) & AuditLog::subject_id.eq(bolt.id))
        .get()
        .await?
        .into_iter()
        .map(|log| log.id)
        .collect();
    assert!(!beta_entries.is_empty());
    for list in [&hidden_ids, &ids(&shown)] {
        assert!(list.iter().all(|id| !beta_entries.contains(id)));
    }

    Ok(())
}

#[laravel::test]
async fn without_moves_the_history_matches_the_full_one_minus_moves(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock = main_location(&s.alpha).await?;
    set_price_here(&app, &s.alpha_user, "alpha", &bolt, json!("12")).await;
    receive(&s.alpha, &bolt, &stock, "4", "10").await?;
    // Shared edits from both companies, and Beta's own settings and moves.
    save_product(
        &app,
        &s.alpha_user,
        "alpha",
        &bolt,
        json!({ "name": "Hex bolt M8 zinc" }),
    )
    .await?;
    let renamed = Product::find_or_fail(bolt.id).await?;
    save_product(
        &app,
        &s.beta_user,
        "beta",
        &renamed,
        json!({ "description": "From Beta" }),
    )
    .await?;
    receive(&s.beta, &bolt, &main_location(&s.beta).await?, "2", "3").await?;
    set_price_here(&app, &s.beta_user, "beta", &bolt, json!("8")).await;
    receive(&s.alpha, &bolt, &stock, "1", "10").await?;
    set_price_here(&app, &s.alpha_user, "alpha", &bolt, json!("13")).await;

    // Both readers hold products:edit, so only the moves differ.
    let without = alpha_member(
        &s,
        "nomoves@drift.test",
        &["inventory_manager"],
        &[(Permission::StockMovementsView, false)],
    )
    .await?;
    let with = alpha_member(&s, "moves@drift.test", &["inventory_manager"], &[]).await?;
    let hidden = page_history(&app, &without, alpha_page(&bolt)).await;
    let shown = page_history(&app, &with, alpha_page(&bolt)).await;

    let expected: Vec<&Value> = shown
        .iter()
        .filter(|entry| entry["recordType"] != "stock_move")
        .collect();
    assert_eq!(hidden.iter().collect::<Vec<_>>(), expected);
    assert_eq!(shown.len() - hidden.len(), 2, "Alpha's two moves");
    // The shared edit made from Beta shows in Alpha for both.
    assert!(hidden.iter().any(|entry| {
        entry["recordType"] == "product"
            && entry["changes"]
                .as_array()
                .is_some_and(|changes| changes.iter().any(|c| c["new"] == "From Beta"))
    }));

    Ok(())
}

#[laravel::test]
async fn moves_shown_without_products_edit_still_hide_the_cost(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock, "4", "10").await?;
    receive(&s.alpha, &bolt, &stock, "4", "12").await?;
    set_price_here(&app, &s.alpha_user, "alpha", &bolt, json!("15")).await;

    let inventory = alpha_member(&s, "inv@cost.test", &["inventory_user"], &[]).await?;
    let history = page_history(&app, &inventory, alpha_page(&bolt)).await;
    assert_eq!(
        history
            .iter()
            .filter(|entry| entry["recordType"] == "stock_move")
            .count(),
        2
    );
    let text = serde_json::to_string(&history).expect("json");
    assert!(!text.contains(CompanyProduct::AVERAGE_COST), "{text}");
    // Costs read as money ("11.00", see `money_text`).
    assert!(!text.contains(r#""new":"11.00""#), "the new average cost leaks: {text}");
    // The price change, same record type, still shows.
    assert!(history.iter().any(|entry| entry["recordType"] == "product_settings"));

    // A manager sees both cost changes.
    let manager = alpha_member(&s, "mgr@cost.test", &["inventory_manager"], &[]).await?;
    let text = serde_json::to_string(&page_history(&app, &manager, alpha_page(&bolt)).await).expect("json");
    assert!(text.contains(CompanyProduct::AVERAGE_COST));
    assert!(text.contains(r#""old":"10.00","new":"11.00""#), "{text}");

    Ok(())
}

#[laravel::test]
async fn move_entries_carry_no_cost_for_readers_without_products_edit(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "3", "17.4321").await?;

    let inventory = alpha_member(&s, "inv@nocost.test", &["inventory_user"], &[]).await?;
    let history = page_history(&app, &inventory, alpha_page(&bolt)).await;
    let moves: Vec<&Value> = history
        .iter()
        .filter(|entry| entry["recordType"] == "stock_move")
        .collect();
    assert_eq!(moves.len(), 1);
    let text = serde_json::to_string(&history).expect("json");
    assert!(!text.contains("17.4321"), "{text}");

    Ok(())
}
