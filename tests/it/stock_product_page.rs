//! Sprint 8 Part D: the product page's On hand and Forecast buttons, margin, stock locks and the
//! History rule for stock moves.

use crate::support::{
    TwoCompanies, assert_cannot_reach, edit_form, join, location, main_location, main_warehouse, page_history, product,
    put_in_groups, receive, save_product, set_price_here, two_companies, use_currency,
};
use app::export::Cell;
use app::http::handlers::settings::audit_exports;
use app::http::handlers::settings::audit_logs::{AuditFilters, Visible};
use app::models::{CompanyProduct, Product, ProductType, StockLevel, StockMove, Unit, User};
use app::{access, audit};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// A new member of Alpha in these default groups (one user per permission case).
async fn alpha_member(s: &TwoCompanies, email: &str, groups: &[&str]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Paz Page", email: email }).await?;
    join(&s.alpha, &user).await?;
    put_in_groups(&s.alpha, &user, groups).await?;
    Ok(user)
}

/// Alpha and Beta with Alpha's member as Inventory Manager (dana's access there).
async fn companies() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager"]).await?;
    Ok(s)
}

fn settings_form(changes: Value) -> Value {
    let mut form = json!({ "average_cost": null, "sale_price": null, "reorder_level": null, "purchase_unit_id": null });
    for (key, value) in changes.as_object().expect("an object") {
        form[key] = value.clone();
    }
    form
}

fn page_url(product: &Product) -> String {
    format!("/alpha/products/{}", product.id)
}

// --- Summary buttons ----------------------------------------------------------------------

#[laravel::test]
async fn on_hand_and_forecast_sum_this_companys_levels(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    receive(&s.alpha, &bolt, &stock, "10", "1").await?;
    receive(&s.alpha, &bolt, &shelf, "5.5", "1").await?;
    receive(&s.beta, &bolt, &main_location(&s.beta).await?, "100", "1").await?;
    // Reservations come with Sprint 19; set one straight on the level to see Forecast subtract it.
    let mut level = StockLevel::query()
        .filter(StockLevel::location_id.eq(stock.id) & StockLevel::product_id.eq(bolt.id))
        .first_or_fail()
        .await?;
    audit::transaction(async || {
        update!(level { reserved: d("2") }).await?;
        Ok(())
    })
    .await?;

    app.get(page_url(&bolt))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("stock.onHand", "15.500")
        .equals("stock.forecast", "13.500")
        .equals("stock.unit", "pcs");

    let beta = app
        .get(format!("/beta/products/{}", bolt.id))
        .acting_as(&s.beta_user)
        .await;
    beta.assert_ok()
        .assert_inertia()
        .equals("stock.onHand", "100.000")
        .equals("stock.forecast", "100.000");

    Ok(())
}

#[laravel::test]
async fn a_product_without_stock_shows_zero(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.get(page_url(&bolt))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("stock.onHand", "0.000")
        .equals("stock.forecast", "0.000");

    Ok(())
}

#[laravel::test]
async fn each_button_needs_its_lists_permission(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "3", "1").await?;

    let sales = alpha_member(&s, "sales@page.test", &["sales_manager"]).await?;
    app.get(page_url(&bolt))
        .acting_as(&sales)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("stock");

    let viewer = alpha_member(&s, "viewer@page.test", &["viewer"]).await?;
    app.get(page_url(&bolt))
        .acting_as(&viewer)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("stock.onHand", "3.000")
        .equals("stock.forecast", "3.000");

    Ok(())
}

#[laravel::test]
async fn a_service_shows_no_stock_buttons(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let delivery =
        create!(Product::factory().service() { name: "Delivery", sku: "SRV-DEL", owner_company: &s.alpha }).await?;

    app.get(page_url(&delivery))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("stock");

    Ok(())
}

#[laravel::test]
async fn another_companys_product_page_stays_out_of_reach(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;
    receive(&s.beta, &bolt, &main_location(&s.beta).await?, "7", "1").await?;

    assert_cannot_reach(&app, &s.alpha_user, &format!("/beta/products/{}", bolt.id)).await;

    Ok(())
}

// --- Margin -------------------------------------------------------------------------------

#[laravel::test]
async fn the_margin_is_price_here_less_average_cost(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    set_price_here(&app, &s.alpha_user, "alpha", &bolt, json!("12.5")).await;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "3", "10.3333").await?;

    app.get(page_url(&bolt))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("margin.amount", "2.1667")
        .equals("margin.percent", "17.3");

    Ok(())
}

#[laravel::test]
async fn a_cost_above_the_price_gives_a_negative_margin(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    set_price_here(&app, &s.alpha_user, "alpha", &bolt, json!("10")).await;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "1", "10.25").await?;

    app.get(page_url(&bolt))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("margin.amount", "-0.2500")
        .equals("margin.percent", "-2.5");

    Ok(())
}

#[laravel::test]
async fn no_margin_without_a_price_here_or_a_cost(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let stock = main_location(&s.alpha).await?;

    // A shared PHP price in a USD company is no price here.
    let shared = create!(Product::factory() {
        name: "Shared", sku: "SH-1", owner_company: &s.alpha,
        sale_price: Some(d("12.5")), price_currency: Some("PHP"),
    })
    .await?;
    receive(&s.alpha, &shared, &stock, "1", "5").await?;
    use_currency(&s.alpha, "USD").await?;
    // No cost yet.
    let uncosted = product(&s.alpha, "Uncosted", "UC-1").await?;
    set_price_here(&app, &s.alpha_user, "alpha", &uncosted, json!("12.5")).await;
    // A price of 0.
    let free = product(&s.alpha, "Free", "FR-1").await?;
    set_price_here(&app, &s.alpha_user, "alpha", &free, json!("0")).await;
    receive(&s.alpha, &free, &stock, "1", "5").await?;

    for item in [&shared, &uncosted, &free] {
        let response = app.get(page_url(item)).acting_as(&s.alpha_user).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(page.prop("margin"), Some(&Value::Null), "{}", item.name);
    }

    Ok(())
}

#[laravel::test]
async fn a_shared_price_in_this_currency_gives_a_margin(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let shared = create!(Product::factory() {
        name: "Shared", sku: "SH-1", owner_company: &s.alpha,
        sale_price: Some(d("20")), price_currency: Some(s.alpha.currency.as_str()),
    })
    .await?;
    receive(&s.alpha, &shared, &main_location(&s.alpha).await?, "1", "15").await?;

    app.get(page_url(&shared))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("margin.amount", "5.0000")
        .equals("margin.percent", "25.0");

    Ok(())
}

#[laravel::test]
async fn the_margin_needs_products_edit(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    set_price_here(&app, &s.alpha_user, "alpha", &bolt, json!("12.5")).await;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "3", "10").await?;

    for (email, groups) in [
        ("user@margin.test", &["inventory_user"][..]),
        ("sales@margin.test", &["sales_manager"][..]),
    ] {
        let reader = alpha_member(&s, email, groups).await?;
        app.get(page_url(&bolt))
            .acting_as(&reader)
            .await
            .assert_ok()
            .assert_inertia()
            .missing("margin");
    }

    Ok(())
}

// --- Locks --------------------------------------------------------------------------------

#[laravel::test]
async fn moves_in_any_company_lock_the_type_and_stock_unit(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let pack = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    receive(&s.beta, &bolt, &main_location(&s.beta).await?, "5", "1").await?;

    let url = page_url(&bolt);
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(edit_form(&bolt, json!({ "product_type": "service" })))
        .await
        .assert_invalid(&["product_type"]);
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(edit_form(&bolt, json!({ "stock_unit_id": pack.id })))
        .await
        .assert_invalid(&["stock_unit_id"]);

    let stored = Product::find_or_fail(bolt.id).await?;
    assert_eq!(stored.product_type, ProductType::Stocked);
    assert_eq!(stored.stock_unit_id, Unit::PCS);

    // Other changes still save.
    let renamed = save_product(
        &app,
        &s.alpha_user,
        "alpha",
        &bolt,
        json!({ "name": "Hex bolt M8 zinc" }),
    )
    .await?;
    assert_eq!(renamed.name, "Hex bolt M8 zinc");

    Ok(())
}

#[laravel::test]
async fn without_moves_the_type_and_stock_unit_change(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let pack = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;

    let saved = save_product(&app, &s.alpha_user, "alpha", &bolt, json!({ "stock_unit_id": pack.id })).await?;
    assert_eq!(saved.stock_unit_id, pack.id);
    let saved = save_product(
        &app,
        &s.alpha_user,
        "alpha",
        &saved,
        json!({ "product_type": "service" }),
    )
    .await?;
    assert_eq!(saved.product_type, ProductType::Service);

    Ok(())
}

#[laravel::test]
async fn moves_here_lock_the_average_cost(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "4", "10.5").await?;
    let url = format!("/alpha/products/{}/settings", bolt.id);

    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "average_cost": "9" })))
        .await
        .assert_invalid(&["average_cost"]);
    let row = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("a settings row");
    assert_eq!(row.average_cost, d("10.5"));

    // The same cost at another scale, or none at all, keeps it; the other settings save.
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "average_cost": "10.50", "sale_price": "15" })))
        .await
        .assert_redirect();
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "sale_price": "16" })))
        .await
        .assert_redirect();
    let row = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("a settings row");
    assert_eq!(row.average_cost, d("10.5"));
    assert_eq!(row.sale_price, Some(d("16")));

    // Beta has no moves of it, so Beta still types its opening cost.
    app.put(format!("/beta/products/{}/settings", bolt.id))
        .acting_as(&s.beta_user)
        .json(settings_form(json!({ "average_cost": "9" })))
        .await
        .assert_redirect();
    let row = CompanyProduct::for_company(s.beta.id, bolt.id)
        .await?
        .expect("a settings row");
    assert_eq!(row.average_cost, d("9"));

    Ok(())
}

#[laravel::test]
async fn the_page_says_when_moves_set_the_cost(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "4", "10.5").await?;

    app.get(page_url(&bolt))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("settings.averageCostLocked", true);
    app.get(format!("/beta/products/{}", bolt.id))
        .acting_as(&s.beta_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("settings.averageCostLocked", false);

    Ok(())
}

// --- History ------------------------------------------------------------------------------

#[laravel::test]
async fn stock_move_entries_need_stock_movements_view(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "4", "10.5").await?;
    set_price_here(&app, &s.alpha_user, "alpha", &bolt, json!("12")).await;
    let record_types = |history: Vec<Value>| -> Vec<String> {
        history
            .iter()
            .map(|entry| entry["recordType"].as_str().unwrap_or_default().to_owned())
            .collect()
    };

    let sales = alpha_member(&s, "sales@history.test", &["sales_own"]).await?;
    let seen = record_types(page_history(&app, &sales, page_url(&bolt)).await);
    assert!(!seen.iter().any(|kind| kind == "stock_move"), "{seen:?}");
    assert!(seen.iter().any(|kind| kind == "product_settings"), "{seen:?}");

    let inventory = alpha_member(&s, "inventory@history.test", &["inventory_user"]).await?;
    let seen = record_types(page_history(&app, &inventory, page_url(&bolt)).await);
    assert!(seen.iter().any(|kind| kind == "stock_move"), "{seen:?}");

    Ok(())
}

// --- Reorder level on a Service -----------------------------------------------------------

#[laravel::test]
async fn a_service_keeps_its_reorder_level(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let url = format!("/alpha/products/{}/settings", bolt.id);
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "reorder_level": "5" })))
        .await
        .assert_redirect();

    let service = save_product(
        &app,
        &s.alpha_user,
        "alpha",
        &bolt,
        json!({ "product_type": "service" }),
    )
    .await?;
    assert_eq!(service.product_type, ProductType::Service);
    let level = || async {
        CompanyProduct::for_company(s.alpha.id, bolt.id)
            .await
            .map(|row| row.expect("a settings row").reorder_level)
    };
    assert_eq!(level().await?, Some(d("5")));

    // The form hides it on a Service: saving the other settings, with or without it, keeps it.
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "sale_price": "350" })))
        .await
        .assert_redirect();
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "sale_price": "360", "reorder_level": "5.000" })))
        .await
        .assert_redirect();
    assert_eq!(level().await?, Some(d("5")));
    // A new one is still refused.
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(settings_form(json!({ "reorder_level": "7" })))
        .await
        .assert_invalid(&["reorder_level"]);
    assert_eq!(level().await?, Some(d("5")));

    Ok(())
}

// --- Stale page (fix round) ---------------------------------------------------------------

#[laravel::test]
async fn a_cost_left_as_loaded_keeps_a_newer_receipts_cost(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock, "10", "10").await?;
    // The page loads at 10.0000; a receipt then makes it 11.0000.
    receive(&s.alpha, &bolt, &stock, "10", "12").await?;
    let url = format!("/alpha/products/{}/settings", bolt.id);

    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(settings_form(
            json!({ "average_cost": "10.0000", "average_cost_loaded": "10.0000", "sale_price": "15" }),
        ))
        .await
        .assert_redirect();
    let row = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("a settings row");
    assert_eq!(row.average_cost, d("11"));
    assert_eq!(row.sale_price, Some(d("15")));

    // Typing another cost on the stale page is still refused.
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(settings_form(
            json!({ "average_cost": "9", "average_cost_loaded": "10.0000", "sale_price": "15" }),
        ))
        .await
        .assert_invalid(&["average_cost"]);
    let row = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("a settings row");
    assert_eq!(row.average_cost, d("11"));

    Ok(())
}

#[laravel::test]
async fn the_cost_lock_is_only_told_to_those_who_see_the_cost(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "4", "10.5").await?;

    let carl = alpha_member(&s, "carl@locked.test", &["inventory_user"]).await?;
    app.get(page_url(&bolt))
        .acting_as(&carl)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("settings.averageCost")
        .equals("settings.averageCostLocked", false);

    Ok(())
}

// --- Audit log (user decision 2026-12-08) -------------------------------------------------

/// Alpha with one move of a product and one product edit, so the log has both kinds.
async fn log_with_a_move(s: &TwoCompanies) -> laravel::Result<Product> {
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "4", "10.5").await?;
    Ok(bolt)
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn record_types_of(entries: Option<&Value>) -> Vec<String> {
    entries
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|row| row["recordType"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn filters(query: Value) -> AuditFilters {
    serde_json::from_value(query).expect("valid filters")
}

fn record_type_column(rows: &[Vec<Cell>]) -> Vec<String> {
    rows.iter()
        .map(|row| match &row[3] {
            Cell::Text(text) => text.clone(),
            other => panic!("expected text, got {other:?}"),
        })
        .collect()
}

#[laravel::test]
async fn the_audit_log_hides_moves_without_stock_movements_view(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    log_with_a_move(&s).await?;
    let admin = alpha_member(&s, "admin@audit.test", &[access::ADMINISTRATOR]).await?;

    let response = app.get("/alpha/settings/audit").acting_as(&admin).await;
    let page = response.assert_ok().assert_inertia();
    let kinds = record_types_of(page.prop("entries.data"));
    assert!(!kinds.is_empty(), "the log has other entries");
    assert!(!kinds.iter().any(|kind| kind == StockMove::RECORD_TYPE), "{kinds:?}");
    let events = strings(page.prop("events"));
    assert!(events.contains(&"created".to_owned()));
    assert!(!events.iter().any(|event| event.starts_with("stock.")), "{events:?}");
    let record_types = strings(page.prop("recordTypes"));
    assert!(record_types.contains(&"product".to_owned()));
    assert!(
        !record_types.contains(&StockMove::RECORD_TYPE.to_owned()),
        "{record_types:?}"
    );

    // Asking for them by the filter finds nothing either.
    let response = app
        .get("/alpha/settings/audit?record_type=stock_move")
        .acting_as(&admin)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert!(record_types_of(page.prop("entries.data")).is_empty());

    // The export reads the same query.
    let visible = Visible::to(&admin, &s.alpha).await?;
    assert!(!visible.moves);
    let sheet = audit_exports::sheet(&s.alpha, &filters(json!({})), visible).await?;
    let kinds = record_type_column(&sheet.rows);
    assert!(!kinds.is_empty());
    assert!(!kinds.iter().any(|kind| kind == "Stock move"), "{kinds:?}");
    let sheet = audit_exports::sheet(&s.alpha, &filters(json!({ "event": "stock.received" })), visible).await?;
    assert!(sheet.rows.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_audit_log_shows_moves_with_stock_movements_view(app: Application) -> laravel::Result<()> {
    let s = companies().await?;
    log_with_a_move(&s).await?;
    let admin = alpha_member(&s, "stock-admin@audit.test", &[access::ADMINISTRATOR, "inventory_user"]).await?;

    let response = app.get("/alpha/settings/audit").acting_as(&admin).await;
    let page = response.assert_ok().assert_inertia();
    let kinds = record_types_of(page.prop("entries.data"));
    assert!(kinds.iter().any(|kind| kind == StockMove::RECORD_TYPE), "{kinds:?}");
    assert!(strings(page.prop("events")).contains(&"stock.received".to_owned()));
    assert!(strings(page.prop("recordTypes")).contains(&StockMove::RECORD_TYPE.to_owned()));

    let visible = Visible::to(&admin, &s.alpha).await?;
    assert!(visible.moves);
    let sheet = audit_exports::sheet(&s.alpha, &filters(json!({})), visible).await?;
    assert!(record_type_column(&sheet.rows).contains(&"Stock move".to_owned()));

    Ok(())
}
