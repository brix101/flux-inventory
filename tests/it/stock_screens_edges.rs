//! Sprint 8 Part C (Stock operations and lists): the edges the build's own tests leave open.
//! Each operation and list checks only its own permission, super admins, forged ids in every
//! field and filter, archived locations, reserved stock, size limits on every form, the pickers'
//! `id` search, value rounding, the Moves date range at the company's day edges, exports and
//! their history entry, and one history entry per move.

use std::collections::BTreeMap;

use crate::support::{
    TwoCompanies, assert_cannot_reach, entries, join, location, main_location, main_warehouse, override_access,
    product, put_in_groups, receive, two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::export;
use app::http::handlers::stock_level_exports;
use app::http::handlers::stock_levels::StockFilters;
use app::http::handlers::stock_move_exports;
use app::http::handlers::stock_moves::MoveFilters;
use app::models::{
    AuditLog, Company, Location, Product, ProductType, StockLevel, StockMove, Unit, UnitCategory, User, Warehouse,
};
use laravel::db;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

// --- Helpers ----------------------------------------------------------------------------------

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

async fn member(company: &Company, name: &str, email: &str, groups: &[&str]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, groups).await?;
    Ok(user)
}

/// An Inventory Manager and Administrator of `company` (every stock permission, `products:edit`
/// and `data:export`) with these permissions taken away.
async fn manager_without(company: &Company, email: &str, without: &[Permission]) -> laravel::Result<User> {
    let user = member(
        company,
        "Max Manager",
        email,
        &["inventory_manager", access::ADMINISTRATOR],
    )
    .await?;
    let overrides: BTreeMap<Permission, bool> = without.iter().map(|permission| (*permission, false)).collect();
    audit::transaction(async || access::set_overrides(company, &user, &overrides).await).await?;
    Ok(user)
}

async fn post(app: &Application, user: &User, url: &str, body: Value) -> TestResponse {
    app.post(url).acting_as(user).json(body).await
}

async fn get_json(app: &Application, user: &User, url: &str) -> TestResponse {
    app.get(url).acting_as(user).header("accept", "application/json").await
}

/// The first message on `field` of a 422 answer.
fn message(response: &TestResponse, field: &str) -> String {
    response.json()["errors"][field][0]
        .as_str()
        .unwrap_or_else(|| panic!("no error on {field}: {}", response.json()))
        .to_owned()
}

async fn moves_of(product: &Product) -> laravel::Result<Vec<StockMove>> {
    StockMove::query()
        .filter(StockMove::product_id.eq(product.id))
        .order_by(StockMove::id)
        .get()
        .await
}

async fn on_hand(location_id: i64, product: &Product) -> laravel::Result<Decimal> {
    Ok(StockLevel::query()
        .filter(StockLevel::location_id.eq(location_id) & StockLevel::product_id.eq(product.id))
        .first()
        .await?
        .map(|level| level.quantity)
        .unwrap_or_default())
}

async fn audit_count() -> laravel::Result<u64> {
    AuditLog::query().count().await
}

async fn archive(location: &Location) -> laravel::Result<()> {
    let mut location = location.clone();
    audit::transaction(async || {
        update!(location { active: false }).await?;
        Ok(())
    })
    .await
}

/// A list page's rows as `user` sees them.
async fn rows(app: &Application, user: &User, url: &str, prop: &str) -> Vec<Value> {
    let response = app.get(url).acting_as(user).await;
    response
        .assert_ok()
        .assert_inertia()
        .prop(&format!("{prop}.data"))
        .and_then(Value::as_array)
        .cloned()
        .expect("rows")
}

fn stock_filters(query: Value) -> StockFilters {
    serde_json::from_value(query).expect("stock filters")
}

fn move_filters(query: Value) -> MoveFilters {
    serde_json::from_value(query).expect("move filters")
}

/// Sets a move's time, as if it had been written then (moves are never updated by the app).
async fn date_move(stock_move: &StockMove, at: &str) -> laravel::Result<()> {
    let id = stock_move.id;
    db::query!("UPDATE stock_moves SET created_at = cast({at} as timestamptz) WHERE id = {id}")
        .statement()
        .await?;
    Ok(())
}

async fn exported(company: &Company) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id) & AuditLog::event.eq("data.exported"))
        .order_by(AuditLog::id)
        .get()
        .await
}

fn change(entry: &AuditLog, field: &str) -> Option<String> {
    entry
        .changes
        .0
        .iter()
        .find(|change| change.field == field)
        .and_then(|change| change.new.clone())
}

struct Setup {
    s: TwoCompanies,
    bolt: Product,
    stock: Location,
    shelf: Location,
}

/// Alpha with 10 Hex bolts at WH/Stock (cost 1.00) and an empty WH/Shelf A.
async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    receive(&s.alpha, &bolt, &stock, "10", "1.00").await?;
    Ok(Setup { s, bolt, stock, shelf })
}

// --- Permissions ------------------------------------------------------------------------------

#[laravel::test]
async fn each_operation_checks_only_its_own_permission(app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, stock, shelf } = setup().await?;
    let receipt = json!({ "product_id": bolt.id, "to_location_id": stock.id, "quantity": "1", "note": "Delivery", "unit_price": "1" });
    let adjustment = json!({
        "product_id": bolt.id, "location_id": stock.id, "direction": "add", "quantity": "1", "reason": "found",
    });
    let transfer = json!({
        "product_id": bolt.id, "from_location_id": stock.id, "to_location_id": shelf.id, "quantity": "1",
    });
    // A manual receipt (no purchase order) needs Adjust; `stock-movements:create` alone gives nothing.
    let operations = [
        (Permission::StockMovementsAdjust, "/alpha/stock/receipts", &receipt),
        (
            Permission::StockMovementsAdjust,
            "/alpha/stock/adjustments",
            &adjustment,
        ),
        (Permission::StockMovementsTransfer, "/alpha/stock/transfers", &transfer),
    ];

    // One user per missing permission (permissions load once per request and test).
    let missing_ones = [
        Permission::StockMovementsCreate,
        Permission::StockMovementsAdjust,
        Permission::StockMovementsTransfer,
    ];
    for (n, missing) in missing_ones.iter().enumerate() {
        let user = manager_without(&s.alpha, &format!("m{n}@test.test"), &[*missing]).await?;
        for (permission, url, body) in &operations {
            let response = post(&app, &user, url, (*body).clone()).await;
            if permission == missing {
                response.assert_status(403);
            } else {
                response.assert_redirect();
            }
        }
    }
    // 1 setup receipt + 3 allowed without Create, 1 without Adjust, 2 without Transfer.
    assert_eq!(moves_of(&bolt).await?.len(), 7);

    // A super admin who is in no group (and not even a member) may do all three.
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;
    for (_, url, body) in &operations {
        post(&app, &admin, url, (*body).clone()).await.assert_redirect();
    }
    assert_eq!(moves_of(&bolt).await?.len(), 10);
    for url in ["/alpha/stock", "/alpha/stock/moves"] {
        app.get(url).acting_as(&admin).await.assert_ok();
    }

    Ok(())
}

#[laravel::test]
async fn each_list_and_export_checks_only_its_own_view_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let no_levels = manager_without(&s.alpha, "a@test.test", &[Permission::StockLevelsView]).await?;
    let no_moves = manager_without(&s.alpha, "b@test.test", &[Permission::StockMovementsView]).await?;

    app.get("/alpha/stock").acting_as(&no_levels).await.assert_status(403);
    get_json(&app, &no_levels, "/alpha/stock/export")
        .await
        .assert_status(403);
    app.get("/alpha/stock/moves").acting_as(&no_levels).await.assert_ok();
    get_json(&app, &no_levels, "/alpha/stock/moves/export")
        .await
        .assert_ok();

    app.get("/alpha/stock/moves")
        .acting_as(&no_moves)
        .await
        .assert_status(403);
    get_json(&app, &no_moves, "/alpha/stock/moves/export")
        .await
        .assert_status(403);
    app.get("/alpha/stock").acting_as(&no_moves).await.assert_ok();
    get_json(&app, &no_moves, "/alpha/stock/export").await.assert_ok();

    // Refused exports write no history.
    assert_eq!(exported(&s.alpha).await?.len(), 2);

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_moves_nothing_in_beta_even_with_a_full_form(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager", access::ADMINISTRATOR]).await?;
    let bolt = product(&s.beta, "Hex bolt", "HB-1").await?;
    let beta_stock = main_location(&s.beta).await?;
    let beta_shelf = location(&s.beta, &main_warehouse(&s.beta).await?, "Shelf A").await?;
    receive(&s.beta, &bolt, &beta_stock, "5", "1.00").await?;
    let before = audit_count().await?;

    for (url, body) in [
        (
            "/beta/stock/receipts",
            json!({ "product_id": bolt.id, "to_location_id": beta_stock.id, "quantity": "1", "note": "Delivery", "unit_price": "1" }),
        ),
        (
            "/beta/stock/adjustments",
            json!({
                "product_id": bolt.id, "location_id": beta_stock.id, "direction": "remove",
                "quantity": "5", "reason": "lost",
            }),
        ),
        (
            "/beta/stock/transfers",
            json!({
                "product_id": bolt.id, "from_location_id": beta_stock.id, "to_location_id": beta_shelf.id,
                "quantity": "5",
            }),
        ),
    ] {
        let status = post(&app, &s.alpha_user, url, body).await.status().as_u16();
        assert!(status == 403 || status == 404, "{url} gave {status}");
    }
    for url in [
        "/beta/stock",
        "/beta/stock/moves",
        "/beta/stock/export",
        "/beta/stock/moves/export",
        "/beta/stock?group_by=location",
    ] {
        assert_cannot_reach(&app, &s.alpha_user, url).await;
    }
    assert_eq!(on_hand(beta_stock.id, &bolt).await?, d("5"));
    assert_eq!(moves_of(&bolt).await?.len(), 1);
    assert_eq!(audit_count().await?, before, "nothing logged");

    Ok(())
}

// --- Forged ids -------------------------------------------------------------------------------

#[laravel::test]
async fn betas_ids_in_every_field_and_filter_find_nothing_and_leak_nothing(app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, stock, .. } = setup().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager", access::ADMINISTRATOR]).await?;
    let user = &s.alpha_user;
    let north = create!(Warehouse {
        company_id: s.beta.id,
        name: "Secret North",
        code: "SN"
    })
    .await?;
    let beta_secret = location(&s.beta, &north, "Vault").await?;
    receive(&s.beta, &bolt, &beta_secret, "7", "3.00").await?;

    // Both ends of a transfer in Beta: refused on the first field, nothing moves.
    post(
        &app,
        user,
        "/alpha/stock/transfers",
        json!({
            "product_id": bolt.id, "from_location_id": beta_secret.id,
            "to_location_id": main_location(&s.beta).await?.id, "quantity": "1",
        }),
    )
    .await
    .assert_invalid(&["from_location_id"]);
    assert_eq!(on_hand(beta_secret.id, &bolt).await?, d("7"));

    // Beta's warehouse and location in Alpha's filters: no rows, and Beta's names stay hidden.
    for url in [
        format!("/alpha/stock?warehouse={}", north.id),
        format!("/alpha/stock?location={}&empty=1", beta_secret.id),
    ] {
        assert!(rows(&app, user, &url, "levels").await.is_empty(), "{url}");
    }
    let page = app
        .get(format!("/alpha/stock/moves?location={}", beta_secret.id))
        .acting_as(user)
        .await;
    let page = page.assert_ok().assert_inertia();
    let body = page.prop("locations").cloned().unwrap_or_default().to_string();
    assert!(
        !body.contains("Vault") && !body.contains("SN/"),
        "Beta's location offered: {body}"
    );

    get_json(&app, user, &format!("/alpha/stock/export?warehouse={}", north.id))
        .await
        .assert_ok();
    get_json(
        &app,
        user,
        &format!("/alpha/stock/moves/export?location={}", beta_secret.id),
    )
    .await
    .assert_ok();
    let logged = exported(&s.alpha).await?;
    assert_eq!(logged.len(), 2);
    for entry in &logged {
        let filters = change(entry, "Filters").unwrap_or_default();
        assert!(
            !filters.contains("Secret") && !filters.contains("Vault"),
            "Beta's name in Alpha's log: {filters}"
        );
        assert_eq!(change(entry, "Rows").as_deref(), Some("0"));
    }
    assert_eq!(on_hand(stock.id, &bolt).await?, d("10"));

    Ok(())
}

// --- Visibility in the pickers ----------------------------------------------------------------

#[laravel::test]
async fn the_pickers_id_search_follows_the_same_rules(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    let service = create!(Product::factory() {
        name: "Fitting", sku: "SV-1", owner_company: &s.alpha, product_type: ProductType::Service,
    })
    .await?;
    let beta_hidden = product(&s.alpha, "Beta-hidden bolt", "BH-1").await?;
    audit::transaction(async || {
        create!(app::models::CompanyProduct::factory().for_product(&beta_hidden) { company_id: s.beta.id, active: false })
            .await?;
        Ok(())
    })
    .await?;

    let count = |response: TestResponse| response.assert_ok().json().as_array().map(Vec::len);
    let url = |id: i64, stocked: bool| {
        format!(
            "/alpha/products/search?id={id}{}",
            if stocked { "&stocked=1" } else { "" }
        )
    };
    assert_eq!(
        count(get_json(&app, &s.alpha_user, &url(service.id, true)).await),
        Some(0)
    );
    assert_eq!(
        count(get_json(&app, &s.alpha_user, &url(service.id, false)).await),
        Some(1)
    );
    // Hidden only in Beta: Alpha still finds it.
    assert_eq!(
        count(get_json(&app, &s.alpha_user, &url(beta_hidden.id, true)).await),
        Some(1)
    );
    assert_eq!(count(get_json(&app, &s.alpha_user, &url(999_999, true)).await), Some(0));
    // An id and a term that doesn't match it: nothing.
    let mismatch = format!("{}&q=zzz", url(beta_hidden.id, true));
    assert_eq!(count(get_json(&app, &s.alpha_user, &mismatch).await), Some(0));
    // The search needs `products:view`.
    let nobody = member(&s.alpha, "No Body", "nobody@test.test", &[]).await?;
    get_json(&app, &nobody, &url(beta_hidden.id, true))
        .await
        .assert_status(403);

    Ok(())
}

// --- Receipts ---------------------------------------------------------------------------------

#[laravel::test]
async fn a_receipt_by_someone_without_products_edit_logs_one_entry_and_no_cost(
    app: Application,
) -> laravel::Result<()> {
    let Setup { s, bolt, stock, .. } = setup().await?;
    let clerk = member(&s.alpha, "Cleo Clerk", "cleo@test.test", &["inventory_user"]).await?;
    override_access(&s.alpha, &clerk, &[(Permission::StockMovementsAdjust, true)]).await?;
    let before = audit_count().await?;

    // A tampered price and a tampered client total are both ignored.
    post(
        &app,
        &clerk,
        "/alpha/stock/receipts",
        json!({
            "product_id": bolt.id, "to_location_id": stock.id, "quantity": "5", "note": "Delivery", "unit_price": "99",
            "unit_cost": "99", "total": "495",
        }),
    )
    .await
    .assert_redirect();
    let moves = moves_of(&bolt).await?;
    assert_eq!(moves[1].unit_cost.to_string(), "1.0000");
    assert_eq!(moves[1].average_cost_after.to_string(), "1.0000");
    assert_eq!(moves[1].quantity_after.to_string(), "15.000");
    // One stock_move entry, and no "Average cost" entry: the average didn't change.
    assert_eq!(audit_count().await?, before + 1);
    let logged = entries("stock_move", moves[1].id).await?;
    assert_eq!(logged[0].event, "stock.received");
    let fields: Vec<&str> = logged[0].changes.0.iter().map(|c| c.field.as_str()).collect();
    assert!(!fields.iter().any(|f| f.to_lowercase().contains("cost")), "{fields:?}");

    // The page tells the dialog not to ask for a price.
    let response = app.get("/alpha/stock").acting_as(&clerk).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("can.setCost"), Some(&json!(false)));

    Ok(())
}

#[laravel::test]
async fn receipt_quantities_and_units_at_their_limits(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let user = &s.alpha_user;
    let stock = main_location(&s.alpha).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let receipt = |changes: Value| {
        let mut body =
            json!({ "product_id": bolt.id, "to_location_id": stock.id, "quantity": "1", "note": "Delivery" });
        for (key, value) in changes.as_object().expect("an object") {
            body[key] = value.clone();
        }
        body
    };

    for quantity in ["0", "-1", "1.2345", "100000000000", "abc"] {
        post(
            &app,
            user,
            "/alpha/stock/receipts",
            receipt(json!({ "quantity": quantity })),
        )
        .await
        .assert_invalid(&["quantity"]);
    }
    for price in ["1.00001", "10000000000", "-0.0001"] {
        post(
            &app,
            user,
            "/alpha/stock/receipts",
            receipt(json!({ "unit_price": price })),
        )
        .await
        .assert_invalid(&["unit_price"]);
    }
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        receipt(json!({ "note": "x".repeat(1001) })),
    )
    .await
    .assert_invalid(&["note"]);
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        receipt(json!({ "unit_id": 999_999 })),
    )
    .await
    .assert_invalid(&["unit_id"]);
    // The largest box count allowed becomes more pcs than can be stored: a field error, not a 500.
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        receipt(json!({ "quantity": "99999999999", "unit_id": box_of_100.id })),
    )
    .await
    .assert_invalid(&["quantity"]);
    assert!(moves_of(&bolt).await?.is_empty());

    // The limits themselves are accepted: 1,000 characters of note, the largest price.
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        receipt(json!({ "note": "n".repeat(1000), "unit_price": "9999999999" })),
    )
    .await
    .assert_redirect();
    let moves = moves_of(&bolt).await?;
    assert_eq!(moves[0].unit_cost.to_string(), "9999999999.0000");
    assert_eq!(moves[0].note.as_ref().map(String::len), Some(1000));

    // Half a gram is 0.0005 kg: rounded half up to 0.001 kg, at a price per gram turned per kg.
    let flour = create!(Product::factory() {
        name: "Flour", sku: "FL-1", owner_company: &s.alpha,
        unit_category_id: UnitCategory::WEIGHT, stock_unit_id: Unit::KG, purchase_unit_id: Unit::KG,
    })
    .await?;
    let gram =
        create!(Unit::factory() { name: "g", unit_category_id: UnitCategory::WEIGHT, factor: d("0.001") }).await?;
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        json!({
            "product_id": flour.id, "to_location_id": stock.id, "quantity": "0.5", "note": "Delivery", "unit_id": gram.id,
            "unit_price": "0.0123",
        }),
    )
    .await
    .assert_redirect();
    let moves = moves_of(&flour).await?;
    assert_eq!(moves[0].quantity.to_string(), "0.001");
    assert_eq!(moves[0].unit_cost.to_string(), "12.3000");
    // 0.4 g is 0.0004 kg: rounds to 0 and is refused.
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        json!({ "product_id": flour.id, "to_location_id": stock.id, "quantity": "0.4", "unit_id": gram.id, "note": "Delivery" }),
    )
    .await
    .assert_invalid(&["quantity"]);
    // A count unit for a weighed product.
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        json!({ "product_id": flour.id, "to_location_id": stock.id, "quantity": "1", "unit_id": box_of_100.id, "note": "Delivery" }),
    )
    .await
    .assert_invalid(&["unit_id"]);
    assert_eq!(moves_of(&flour).await?.len(), 1);

    Ok(())
}

// --- Archived locations, reserved stock, transfers and adjustments ----------------------------

#[laravel::test]
async fn an_archived_location_is_refused_on_its_own_field(app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, stock, shelf } = setup().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let user = &s.alpha_user;
    archive(&shelf).await?;
    let before = audit_count().await?;

    let response = post(
        &app,
        user,
        "/alpha/stock/transfers",
        json!({ "product_id": bolt.id, "from_location_id": stock.id, "to_location_id": shelf.id, "quantity": "1" }),
    )
    .await;
    response.assert_invalid(&["to_location_id"]);
    assert!(message(&response, "to_location_id").contains("archived"));
    post(
        &app,
        user,
        "/alpha/stock/transfers",
        json!({ "product_id": bolt.id, "from_location_id": shelf.id, "to_location_id": stock.id, "quantity": "1" }),
    )
    .await
    .assert_invalid(&["from_location_id"]);
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        json!({ "product_id": bolt.id, "to_location_id": shelf.id, "quantity": "1", "note": "Delivery" }),
    )
    .await
    .assert_invalid(&["to_location_id"]);
    for direction in ["add", "remove"] {
        post(
            &app,
            user,
            "/alpha/stock/adjustments",
            json!({
                "product_id": bolt.id, "location_id": shelf.id, "direction": direction, "quantity": "1",
                "reason": "found",
            }),
        )
        .await
        .assert_invalid(&["location_id"]);
    }
    assert_eq!(moves_of(&bolt).await?.len(), 1);
    assert_eq!(audit_count().await?, before, "failed saves write no history");

    // The dialogs are only offered active locations; the filters keep the archived one.
    let response = app.get("/alpha/stock").acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let offered = page
        .prop("locations")
        .and_then(Value::as_array)
        .cloned()
        .expect("locations");
    let archived = offered
        .iter()
        .find(|option| option["id"] == shelf.id)
        .expect("the archived shelf in the filters");
    assert_eq!(archived["active"], json!(false));

    Ok(())
}

#[laravel::test]
async fn reserved_stock_is_not_available_to_remove_or_move(app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, stock, shelf } = setup().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let user = &s.alpha_user;
    let mut level = StockLevel::query()
        .filter(StockLevel::location_id.eq(stock.id) & StockLevel::product_id.eq(bolt.id))
        .first_or_fail()
        .await?;
    audit::transaction(async || {
        update!(level { reserved: d("7.000") }).await?;
        Ok(())
    })
    .await?;
    let before = audit_count().await?;

    let remove = |quantity: &str| {
        json!({
            "product_id": bolt.id, "location_id": stock.id, "direction": "remove", "quantity": quantity,
            "reason": "stock_count",
        })
    };
    let response = post(&app, user, "/alpha/stock/adjustments", remove("4")).await;
    response.assert_invalid(&["quantity"]);
    assert_eq!(message(&response, "quantity"), "Only 3 pcs available at WH/Stock.");
    post(
        &app,
        user,
        "/alpha/stock/transfers",
        json!({ "product_id": bolt.id, "from_location_id": stock.id, "to_location_id": shelf.id, "quantity": "3.001" }),
    )
    .await
    .assert_invalid(&["quantity"]);
    assert_eq!(audit_count().await?, before);
    assert_eq!(on_hand(stock.id, &bolt).await?, d("10"));

    // Exactly what is available goes; the reserved stays.
    post(&app, user, "/alpha/stock/adjustments", remove("3"))
        .await
        .assert_redirect();
    assert_eq!(on_hand(stock.id, &bolt).await?, d("7"));
    let row = &rows(&app, user, "/alpha/stock", "levels").await[0];
    assert_eq!(
        (
            row["onHand"].as_str(),
            row["reserved"].as_str(),
            row["available"].as_str()
        ),
        (Some("7.000"), Some("7.000"), Some("0.000"))
    );

    Ok(())
}

#[laravel::test]
async fn transfer_and_adjust_forms_refuse_each_bad_value_on_its_field(app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, stock, shelf } = setup().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let user = &s.alpha_user;
    let with = |mut body: Value, changes: Value| {
        for (key, value) in changes.as_object().expect("an object") {
            body[key] = value.clone();
        }
        body
    };
    let transfer = json!({
        "product_id": bolt.id, "from_location_id": stock.id, "to_location_id": shelf.id, "quantity": "1",
    });
    let adjustment = json!({
        "product_id": bolt.id, "location_id": stock.id, "direction": "add", "quantity": "1", "reason": "found",
    });
    let before = audit_count().await?;

    for quantity in ["0", "-1", "1.2345", "100000000000", "1e3"] {
        post(
            &app,
            user,
            "/alpha/stock/transfers",
            with(transfer.clone(), json!({ "quantity": quantity })),
        )
        .await
        .assert_invalid(&["quantity"]);
    }
    post(
        &app,
        user,
        "/alpha/stock/transfers",
        with(transfer.clone(), json!({ "note": "x".repeat(1001) })),
    )
    .await
    .assert_invalid(&["note"]);
    post(
        &app,
        user,
        "/alpha/stock/transfers",
        with(transfer.clone(), json!({ "to_location_id": null })),
    )
    .await
    .assert_invalid(&["to_location_id"]);
    post(
        &app,
        user,
        "/alpha/stock/transfers",
        with(transfer.clone(), json!({ "product_id": "x" })),
    )
    .await
    .assert_invalid(&["product_id"]);
    // Other with only a note of spaces, adding.
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        with(adjustment.clone(), json!({ "reason": "other", "note": "   " })),
    )
    .await
    .assert_invalid(&["note"]);
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        with(adjustment.clone(), json!({ "location_id": null })),
    )
    .await
    .assert_invalid(&["location_id"]);
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        with(adjustment.clone(), json!({ "reason": null })),
    )
    .await
    .assert_invalid(&["reason"]);
    assert_eq!(moves_of(&bolt).await?.len(), 1);
    assert_eq!(audit_count().await?, before);

    // The largest quantity is accepted once; more on top would overflow the column and is refused.
    let crate_item = product(&s.alpha, "Crate", "CR-1").await?;
    let big = json!({
        "product_id": crate_item.id, "location_id": stock.id, "direction": "add", "quantity": "99999999999",
        "reason": "found",
    });
    post(&app, user, "/alpha/stock/adjustments", big.clone())
        .await
        .assert_redirect();
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        with(big, json!({ "quantity": "1" })),
    )
    .await
    .assert_invalid(&["quantity"]);
    assert_eq!(on_hand(stock.id, &crate_item).await?.to_string(), "99999999999.000");

    Ok(())
}

// --- History ----------------------------------------------------------------------------------

#[laravel::test]
async fn each_operation_writes_one_readable_entry_with_its_event(app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, stock, shelf } = setup().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let user = &s.alpha_user;

    let before = audit_count().await?;
    post(
        &app,
        user,
        "/alpha/stock/transfers",
        json!({
            "product_id": bolt.id, "from_location_id": stock.id, "to_location_id": shelf.id, "quantity": "2.5",
            "note": "To the shelf",
        }),
    )
    .await
    .assert_redirect();
    assert_eq!(audit_count().await?, before + 1);
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        json!({
            "product_id": bolt.id, "location_id": shelf.id, "direction": "remove", "quantity": "1",
            "reason": "damaged",
        }),
    )
    .await
    .assert_redirect();
    assert_eq!(audit_count().await?, before + 2);

    let moves = moves_of(&bolt).await?;
    let transfer = entries("stock_move", moves[1].id).await?;
    assert_eq!(transfer.len(), 1);
    assert_eq!(transfer[0].event, "stock.transferred");
    assert_eq!(transfer[0].user_name, "Mia Member");
    assert_eq!(transfer[0].company_id, Some(s.alpha.id));
    let shown: Vec<(String, Option<String>)> = transfer[0]
        .changes
        .0
        .iter()
        .map(|c| (c.field.clone(), c.new.clone()))
        .collect();
    assert!(
        shown.contains(&("Quantity".to_owned(), Some("2.5 pcs".to_owned()))),
        "{shown:?}"
    );
    assert!(
        shown.contains(&("From".to_owned(), Some("WH/Stock".to_owned()))),
        "{shown:?}"
    );
    assert!(
        shown.contains(&("To".to_owned(), Some("WH/Shelf A".to_owned()))),
        "{shown:?}"
    );
    assert!(
        shown.contains(&("Note".to_owned(), Some("To the shelf".to_owned()))),
        "{shown:?}"
    );

    let adjustment = entries("stock_move", moves[2].id).await?;
    assert_eq!(adjustment.len(), 1);
    assert_eq!(adjustment[0].event, "stock.adjusted");
    assert!(
        adjustment[0]
            .changes
            .0
            .iter()
            .any(|c| c.field == "Reason" && c.new.as_deref() == Some("Damaged")),
        "{:?}",
        adjustment[0].changes.0
    );
    // Nothing logged in Beta.
    assert!(
        !AuditLog::query()
            .filter(AuditLog::company_id.eq(s.beta.id) & AuditLog::record_type.eq("stock_move"))
            .exists()
            .await?
    );

    Ok(())
}

// --- Lists ------------------------------------------------------------------------------------

#[laravel::test]
async fn the_value_is_on_hand_times_cost_rounded_half_up_per_row(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let stock = main_location(&s.alpha).await?;
    // 3 × 0.3335 = 1.0005 → 1.00; 3 × 0.3350 = 1.005 → 1.01 (half to even would give 1.00);
    // 7 × 0.1429 = 1.0003 → 1.00.
    for (name, sku, quantity, cost, value) in [
        ("A one", "A-1", "3", "0.3335", "1.00"),
        ("B two", "B-2", "3", "0.3350", "1.01"),
        ("C three", "C-3", "7", "0.1429", "1.00"),
    ] {
        let item = product(&s.alpha, name, sku).await?;
        receive(&s.alpha, &item, &stock, quantity, cost).await?;
        let row = &rows(
            &app,
            &s.alpha_user,
            &format!("/alpha/stock?product={}", item.id),
            "levels",
        )
        .await[0];
        assert_eq!(row["value"], value, "{name}");
    }
    let sheet = stock_level_exports::sheet(&s.alpha_user, &s.alpha, &stock_filters(json!({}))).await?;
    let values: Vec<String> = sheet
        .rows
        .iter()
        .map(|row| match row.last() {
            Some(export::Cell::Amount(amount)) => amount.to_string(),
            other => panic!("expected an amount, got {other:?}"),
        })
        .collect();
    assert_eq!(values, ["1.00", "1.01", "1.00"]);

    Ok(())
}

#[laravel::test]
async fn the_moves_dates_are_days_in_the_companys_timezone(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    assert_eq!(s.alpha.timezone, "Asia/Manila");
    let user = &s.alpha_user;
    let stock = main_location(&s.alpha).await?;
    let mut written = Vec::new();
    for n in 0..4 {
        let item = product(&s.alpha, &format!("Item {n}"), &format!("IT-{n}")).await?;
        written.push(receive(&s.alpha, &item, &stock, "1", "1.00").await?);
    }
    // Manila is UTC+8: 15:59:59 UTC is 23:59:59 there, 16:00 UTC is the next day's midnight. The
    // times run against the id order, so "newest first" must follow the time.
    date_move(&written[0], "2026-12-02T15:59:59Z").await?; // Dec 2, last second
    date_move(&written[1], "2026-12-02T16:00:00Z").await?; // Dec 3, midnight
    date_move(&written[2], "2026-12-01T16:00:00Z").await?; // Dec 2, midnight
    date_move(&written[3], "2026-12-01T15:59:59Z").await?; // Dec 1, last second

    let skus =
        |rows: Vec<Value>| -> Vec<String> { rows.iter().map(|row| row["sku"].as_str().unwrap().to_owned()).collect() };
    assert_eq!(
        skus(rows(&app, user, "/alpha/stock/moves", "moves").await),
        ["IT-1", "IT-0", "IT-2", "IT-3"]
    );
    for (query, expected) in [
        ("from=2026-12-02&to=2026-12-02", vec!["IT-0", "IT-2"]),
        ("to=2026-12-01", vec!["IT-3"]),
        ("from=2026-12-03", vec!["IT-1"]),
        ("from=2026-12-02", vec!["IT-1", "IT-0", "IT-2"]),
        ("from=2026-12-03&to=2026-12-01", vec![]),
    ] {
        let url = format!("/alpha/stock/moves?{query}");
        assert_eq!(skus(rows(&app, user, &url, "moves").await), expected, "{query}");
    }
    // The export reads the same days.
    let sheet = stock_move_exports::sheet(
        user,
        &s.alpha,
        &move_filters(json!({ "from": "2026-12-02", "to": "2026-12-02" })),
    )
    .await?;
    assert_eq!(sheet.rows.len(), 2);
    assert_eq!(sheet.columns[0].header, "Date (Asia/Manila)");

    Ok(())
}

#[laravel::test]
async fn an_unknown_company_timezone_falls_back_to_utc_in_the_moves_filters(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    let stock = main_location(&s.alpha).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    receive(&s.alpha, &bolt, &stock, "1", "1.00").await?;
    let mut alpha = s.alpha.clone();
    audit::transaction(async || {
        update!(alpha {
            timezone: "Mars/Olympus"
        })
        .await?;
        Ok(())
    })
    .await?;

    let sheet = stock_move_exports::sheet(&s.alpha_user, &alpha, &move_filters(json!({}))).await?;
    assert_eq!(sheet.columns[0].header, "Date (UTC)");
    // A date range in the far future must find nothing, as it does with a known zone.
    let found = rows(&app, &s.alpha_user, "/alpha/stock/moves?from=2999-01-01", "moves").await;
    assert!(found.is_empty(), "the date filter was ignored: {} rows", found.len());

    Ok(())
}

#[laravel::test]
async fn searching_for_like_wildcards_matches_them_literally(app: Application) -> laravel::Result<()> {
    let Setup { s, .. } = setup().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    for term in ["%25", "_", "%25%25"] {
        assert!(
            rows(&app, &s.alpha_user, &format!("/alpha/stock?search={term}"), "levels")
                .await
                .is_empty(),
            "stock search {term}"
        );
        assert!(
            rows(
                &app,
                &s.alpha_user,
                &format!("/alpha/stock/moves?search={term}"),
                "moves"
            )
            .await
            .is_empty(),
            "moves search {term}"
        );
    }

    Ok(())
}

// --- Exports ----------------------------------------------------------------------------------

#[laravel::test]
async fn each_export_writes_one_entry_naming_its_list_filters_and_rows(app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, stock, shelf } = setup().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager", access::ADMINISTRATOR]).await?;
    let user = &s.alpha_user;
    app::stock::apply(
        &s.alpha,
        vec![app::stock::NewMove::transfer(bolt.id, stock.id, shelf.id, d("4"))],
    )
    .await?;

    get_json(
        &app,
        user,
        &format!("/alpha/stock/export?location={}&group_by=product", shelf.id),
    )
    .await
    .assert_ok();
    get_json(&app, user, "/alpha/stock/moves/export?kind=transfer")
        .await
        .assert_ok();
    // A cross-site request is refused before anything is read or logged.
    app.get("/alpha/stock/export")
        .acting_as(user)
        .header("sec-fetch-site", "cross-site")
        .await
        .assert_status(403);

    let logged = exported(&s.alpha).await?;
    assert_eq!(logged.len(), 2, "one entry per export");
    assert_eq!(change(&logged[0], "List").as_deref(), Some("Stock"));
    assert_eq!(
        change(&logged[0], "Filters").as_deref(),
        Some("Location WH/Shelf A; grouped by Product")
    );
    assert_eq!(change(&logged[0], "Rows").as_deref(), Some("1"));
    assert_eq!(change(&logged[1], "List").as_deref(), Some("Moves"));
    assert_eq!(change(&logged[1], "Filters").as_deref(), Some("Kind Transfer"));
    assert_eq!(change(&logged[1], "Rows").as_deref(), Some("1"));
    assert_eq!(logged[0].user_id, Some(user.id));

    Ok(())
}
