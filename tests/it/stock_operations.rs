//! Receive, Adjust and Transfer through their handlers, and the stock pickers' product search.

use crate::support::{
    TwoCompanies, entries, join, location, main_location, main_warehouse, override_access, product, put_in_groups,
    receive, two_companies,
};
use app::access::Permission;
use app::models::{CompanyProduct, Product, ProductType, StockLevel, StockMove, Unit, UnitCategory, User};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// A member of `company` in these default groups, with a fixed name.
async fn member(company: &app::models::Company, name: &str, email: &str, groups: &[&str]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, groups).await?;
    Ok(user)
}

/// The only move of the product, or none.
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

async fn post(app: &Application, user: &User, url: &str, body: Value) -> TestResponse {
    app.post(url).acting_as(user).json(body).await
}

#[laravel::test]
async fn each_operation_needs_its_own_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    receive(&s.alpha, &bolt, &stock, "10", "1.00").await?;
    let viewer = member(&s.alpha, "Vic Viewer", "vic@test.test", &["viewer"]).await?;
    let clerk = member(&s.alpha, "Cleo Clerk", "cleo@test.test", &["inventory_user"]).await?;
    let manager = member(&s.alpha, "Max Manager", "max@test.test", &["inventory_manager"]).await?;

    let receipt = json!({
        "product_id": bolt.id, "to_location_id": stock.id, "note": "Delivery", "quantity": "1", "unit_price": "1",
    });
    let adjustment = json!({
        "product_id": bolt.id, "location_id": stock.id, "direction": "remove", "quantity": "1", "reason": "damaged",
    });
    let transfer = json!({
        "product_id": bolt.id, "from_location_id": stock.id, "to_location_id": shelf.id, "quantity": "1",
    });

    // Refused before the form is checked: an empty body gets the same 403.
    post(&app, &viewer, "/alpha/stock/receipts", receipt.clone())
        .await
        .assert_status(403);
    post(&app, &viewer, "/alpha/stock/receipts", json!({}))
        .await
        .assert_status(403);
    post(&app, &clerk, "/alpha/stock/adjustments", adjustment.clone())
        .await
        .assert_status(403);
    // A receipt without a purchase order is an adjustment: `stock-movements:create` isn't enough.
    post(&app, &clerk, "/alpha/stock/receipts", receipt.clone())
        .await
        .assert_status(403);
    post(&app, &viewer, "/alpha/stock/transfers", transfer.clone())
        .await
        .assert_status(403);
    assert_eq!(moves_of(&bolt).await?.len(), 1, "only the setup's receipt");

    post(&app, &manager, "/alpha/stock/receipts", receipt)
        .await
        .assert_redirect();
    post(&app, &clerk, "/alpha/stock/transfers", transfer)
        .await
        .assert_redirect();
    post(&app, &manager, "/alpha/stock/adjustments", adjustment)
        .await
        .assert_redirect();
    assert_eq!(on_hand(stock.id, &bolt).await?, d("9"), "10 + 1 − 1 moved − 1 damaged");
    assert_eq!(on_hand(shelf.id, &bolt).await?, d("1"));

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_cannot_move_beta_stock(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let bolt = product(&s.beta, "Hex bolt", "HB-1").await?;
    let beta_stock = main_location(&s.beta).await?;
    let beta_shelf = location(&s.beta, &main_warehouse(&s.beta).await?, "Shelf A").await?;
    receive(&s.beta, &bolt, &beta_stock, "5", "1.00").await?;

    let status = post(
        &app,
        &s.alpha_user,
        "/beta/stock/transfers",
        json!({ "product_id": bolt.id, "from_location_id": beta_stock.id, "to_location_id": beta_shelf.id, "quantity": "5" }),
    )
    .await
    .status()
    .as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    for url in ["/beta/stock/receipts", "/beta/stock/adjustments"] {
        let status = post(&app, &s.alpha_user, url, json!({})).await.status().as_u16();
        assert!(status == 403 || status == 404, "{url} gave {status}");
    }
    assert_eq!(on_hand(beta_stock.id, &bolt).await?, d("5"));
    assert_eq!(moves_of(&bolt).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn another_companys_location_is_refused_on_its_own_field(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    receive(&s.alpha, &bolt, &stock, "5", "1.00").await?;

    post(
        &app,
        &s.alpha_user,
        "/alpha/stock/transfers",
        json!({ "product_id": bolt.id, "from_location_id": stock.id, "to_location_id": beta_stock.id, "quantity": "1" }),
    )
    .await
    .assert_invalid(&["to_location_id"]);
    post(
        &app,
        &s.alpha_user,
        "/alpha/stock/transfers",
        json!({ "product_id": bolt.id, "from_location_id": beta_stock.id, "to_location_id": stock.id, "quantity": "1" }),
    )
    .await
    .assert_invalid(&["from_location_id"]);
    // Adjust has one location field, whichever way it goes.
    for direction in ["add", "remove"] {
        post(
            &app,
            &s.alpha_user,
            "/alpha/stock/adjustments",
            json!({
                "product_id": bolt.id, "location_id": beta_stock.id, "direction": direction,
                "quantity": "1", "reason": "found",
            }),
        )
        .await
        .assert_invalid(&["location_id"]);
    }
    post(
        &app,
        &s.alpha_user,
        "/alpha/stock/receipts",
        json!({ "product_id": bolt.id, "to_location_id": beta_stock.id, "note": "Delivery", "quantity": "1" }),
    )
    .await
    .assert_invalid(&["to_location_id"]);

    assert_eq!(moves_of(&bolt).await?.len(), 1, "only the setup's receipt");
    assert_eq!(on_hand(beta_stock.id, &bolt).await?, d("0"));

    Ok(())
}

#[laravel::test]
async fn a_receipt_without_products_edit_comes_in_at_the_current_average(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let clerk = member(&s.alpha, "Cleo Clerk", "cleo@test.test", &["inventory_user"]).await?;
    override_access(&s.alpha, &clerk, &[(Permission::StockMovementsAdjust, true)]).await?;
    let manager = member(&s.alpha, "Max Manager", "max@test.test", &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock, "10", "5.00").await?;

    post(
        &app,
        &clerk,
        "/alpha/stock/receipts",
        json!({ "product_id": bolt.id, "to_location_id": stock.id, "note": "Delivery", "quantity": "10", "unit_price": "99.00" }),
    )
    .await
    .assert_redirect();
    let moves = moves_of(&bolt).await?;
    assert_eq!(moves[1].unit_cost, d("5"), "the price was ignored");
    assert_eq!(moves[1].quantity, d("10"));
    let settings = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("settings");
    assert_eq!(settings.average_cost, d("5"));

    // A cost keeper's price counts: (20 × 5 + 20 × 8) ÷ 40 = 6.5.
    post(
        &app,
        &manager,
        "/alpha/stock/receipts",
        json!({ "product_id": bolt.id, "to_location_id": stock.id, "note": "Delivery", "quantity": "20", "unit_price": "8.00" }),
    )
    .await
    .assert_redirect();
    let moves = moves_of(&bolt).await?;
    assert_eq!(moves[2].unit_cost, d("8"));
    assert_eq!(moves[2].average_cost_after, d("6.5"));

    // A cost keeper must give the price: a blank one would value a first receipt at 0.
    for price in [json!(null), json!(""), json!("  ")] {
        post(
            &app,
            &manager,
            "/alpha/stock/receipts",
            json!({ "product_id": bolt.id, "to_location_id": stock.id, "quantity": "1", "note": "Delivery", "unit_price": price }),
        )
        .await
        .assert_invalid(&["unit_price"]);
    }
    post(
        &app,
        &manager,
        "/alpha/stock/receipts",
        json!({ "product_id": bolt.id, "to_location_id": stock.id, "quantity": "1", "note": "Delivery" }),
    )
    .await
    .assert_invalid(&["unit_price"]);
    assert_eq!(moves_of(&bolt).await?.len(), 3);

    // Someone without `products:edit` never sees the price, so even a bad one is ignored.
    for price in ["-1", "abc", "1.23456"] {
        post(
            &app,
            &clerk,
            "/alpha/stock/receipts",
            json!({ "product_id": bolt.id, "to_location_id": stock.id, "quantity": "1", "note": "Delivery", "unit_price": price }),
        )
        .await
        .assert_redirect();
    }
    let moves = moves_of(&bolt).await?;
    assert_eq!(moves.len(), 6);
    assert!(moves[3..].iter().all(|stock_move| stock_move.unit_cost == d("6.5")));

    Ok(())
}

#[laravel::test]
async fn a_receipt_in_boxes_is_converted_to_the_stock_unit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;

    post(
        &app,
        &s.alpha_user,
        "/alpha/stock/receipts",
        json!({
            "product_id": bolt.id, "to_location_id": stock.id, "quantity": "5", "unit_id": box_of_100.id,
            "unit_price": "250.00", "note": "Delivery 12",
        }),
    )
    .await
    .assert_redirect();

    let moves = moves_of(&bolt).await?;
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0].quantity.to_string(), "500.000");
    assert_eq!(moves[0].unit_cost.to_string(), "2.5000");
    assert_eq!(moves[0].note.as_deref(), Some("Delivery 12"));
    assert_eq!(on_hand(stock.id, &bolt).await?, d("500"));

    // One history entry, by the person who received it.
    let logged = entries("stock_move", moves[0].id).await?;
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0].event, "stock.received");
    assert_eq!(logged[0].user_name, "Mia Member");

    Ok(())
}

#[laravel::test]
async fn a_receipt_without_a_unit_uses_the_companys_purchase_unit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    let box_of_10 = create!(Unit::factory() { name: "Box of 10", factor: Decimal::from(10) }).await?;
    create!(CompanyProduct::factory().for_product(&bolt) {
        company_id: s.alpha.id,
        purchase_unit_id: Some(box_of_10.id),
    })
    .await?;

    post(
        &app,
        &s.alpha_user,
        "/alpha/stock/receipts",
        json!({ "product_id": bolt.id, "to_location_id": stock.id, "note": "Delivery", "quantity": "3", "unit_price": "40.00" }),
    )
    .await
    .assert_redirect();

    let moves = moves_of(&bolt).await?;
    assert_eq!(moves[0].quantity, d("30"));
    assert_eq!(moves[0].unit_cost, d("4"));

    Ok(())
}

#[laravel::test]
async fn refusals_show_on_their_fields(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    let kg = Unit::find_or_fail(Unit::KG).await?;
    receive(&s.alpha, &bolt, &stock, "5", "1.00").await?;
    let user = &s.alpha_user;
    let adjust = |changes: Value| {
        let mut body = json!({
            "product_id": bolt.id, "location_id": stock.id, "direction": "remove", "quantity": "1", "reason": "damaged",
        });
        for (key, value) in changes.as_object().expect("an object") {
            body[key] = value.clone();
        }
        body
    };

    // Other needs a note.
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        adjust(json!({ "reason": "other" })),
    )
    .await
    .assert_invalid(&["note"]);
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        adjust(json!({ "reason": "other", "note": "  " })),
    )
    .await
    .assert_invalid(&["note"]);
    // Taking more than is there, by adjusting or moving it.
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        adjust(json!({ "quantity": "6" })),
    )
    .await
    .assert_invalid(&["quantity"]);
    post(
        &app,
        user,
        "/alpha/stock/transfers",
        json!({ "product_id": bolt.id, "from_location_id": stock.id, "to_location_id": shelf.id, "quantity": "5.001" }),
    )
    .await
    .assert_invalid(&["quantity"]);
    // Zero, negative, too many decimals, too large.
    for quantity in ["0", "-1", "1.2345", "100000000000"] {
        post(
            &app,
            user,
            "/alpha/stock/adjustments",
            adjust(json!({ "quantity": quantity })),
        )
        .await
        .assert_invalid(&["quantity"]);
    }
    post(
        &app,
        user,
        "/alpha/stock/transfers",
        json!({ "product_id": bolt.id, "from_location_id": stock.id, "to_location_id": stock.id, "quantity": "1" }),
    )
    .await
    .assert_invalid(&["to_location_id"]);
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        adjust(json!({ "note": "x".repeat(1001) })),
    )
    .await
    .assert_invalid(&["note"]);
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        adjust(json!({ "reason": "sold" })),
    )
    .await
    .assert_invalid(&["reason"]);
    post(
        &app,
        user,
        "/alpha/stock/adjustments",
        adjust(json!({ "direction": "sideways" })),
    )
    .await
    .assert_invalid(&["direction"]);

    let receipt = |changes: Value| {
        let mut body = json!({
            "product_id": bolt.id, "to_location_id": stock.id, "note": "Delivery", "quantity": "1", "unit_price": "1",
        });
        for (key, value) in changes.as_object().expect("an object") {
            body[key] = value.clone();
        }
        body
    };
    for price in ["-1", "1.23456", "10000000000"] {
        post(
            &app,
            user,
            "/alpha/stock/receipts",
            receipt(json!({ "unit_price": price })),
        )
        .await
        .assert_invalid(&["unit_price"]);
    }
    // A unit of another category, and a quantity too small for the stock unit.
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        receipt(json!({ "unit_id": kg.id })),
    )
    .await
    .assert_invalid(&["unit_id"]);
    let tiny = create!(Unit::factory() { name: "Speck", factor: d("0.0001") }).await?;
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        receipt(json!({ "unit_id": tiny.id, "quantity": "1" })),
    )
    .await
    .assert_invalid(&["quantity"]);
    // A price per gram that is too large per kilogram shows on the price, not a hidden field.
    let flour = create!(Product::factory() {
        name: "Flour",
        sku: "FL-1",
        owner_company: &s.alpha,
        unit_category_id: UnitCategory::WEIGHT,
        stock_unit_id: Unit::KG,
        purchase_unit_id: Unit::KG,
    })
    .await?;
    let gram =
        create!(Unit::factory() { name: "g", unit_category_id: UnitCategory::WEIGHT, factor: d("0.001") }).await?;
    post(
        &app,
        user,
        "/alpha/stock/receipts",
        json!({
            "product_id": flour.id, "to_location_id": stock.id, "quantity": "1000", "note": "Delivery", "unit_id": gram.id,
            "unit_price": "9999999999",
        }),
    )
    .await
    .assert_invalid(&["unit_price"]);

    assert_eq!(
        moves_of(&bolt).await?.len(),
        1,
        "nothing written but the setup's receipt"
    );
    assert_eq!(on_hand(stock.id, &bolt).await?, d("5"));

    Ok(())
}

#[laravel::test]
async fn a_service_gets_no_stock(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let assembly = create!(Product::factory() {
        name: "Assembly",
        sku: "SV-1",
        owner_company: &s.alpha,
        product_type: ProductType::Service,
    })
    .await?;
    let stock = main_location(&s.alpha).await?;

    post(
        &app,
        &s.alpha_user,
        "/alpha/stock/receipts",
        json!({ "product_id": assembly.id, "to_location_id": stock.id, "note": "Delivery", "quantity": "1" }),
    )
    .await
    .assert_invalid(&["product_id"]);
    post(
        &app,
        &s.alpha_user,
        "/alpha/stock/receipts",
        json!({ "product_id": 999_999, "to_location_id": stock.id, "note": "Delivery", "quantity": "1" }),
    )
    .await
    .assert_invalid(&["product_id"]);
    assert!(moves_of(&assembly).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_dialog_post_redirects_back_with_a_toast(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock, "5", "1.00").await?;

    app.post("/alpha/stock/adjustments")
        .acting_as(&s.alpha_user)
        .from("/alpha/stock")
        .json(json!({
            "product_id": bolt.id, "location_id": stock.id, "direction": "add", "quantity": "2.5", "reason": "found",
        }))
        .await
        .assert_redirect_to("/alpha/stock");
    assert_eq!(on_hand(stock.id, &bolt).await?, d("7.5"));

    Ok(())
}

/// The stock pickers' search as `user` sees it.
async fn stocked_search(app: &Application, user: &User, q: &str) -> Vec<Value> {
    let response = app
        .get(format!("/alpha/products/search?stocked=1&q={q}"))
        .acting_as(user)
        .header("accept", "application/json")
        .await;
    response.assert_ok();
    response.json().as_array().cloned().expect("a list of options")
}

#[laravel::test]
async fn the_stock_pickers_find_only_stocked_products_shown_here(app: Application) -> laravel::Result<()> {
    let s: TwoCompanies = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    let box_of_10 = create!(Unit::factory() { name: "Box of 10", factor: Decimal::from(10) }).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    create!(Product::factory() {
        name: "Hex fitting service",
        sku: "HB-SV",
        owner_company: &s.alpha,
        product_type: ProductType::Service,
    })
    .await?;
    let mut archived = product(&s.alpha, "Hex bolt old", "HB-OLD").await?;
    let hidden = product(&s.alpha, "Hex bolt hidden", "HB-HID").await?;
    let hidden_in_beta = product(&s.alpha, "Hex bolt Beta-hidden", "HB-BH").await?;
    app::audit::transaction(async || {
        update!(archived { active: false }).await?;
        create!(CompanyProduct::factory().for_product(&hidden) { company_id: s.alpha.id, active: false }).await?;
        create!(CompanyProduct::factory().for_product(&hidden_in_beta) { company_id: s.beta.id, active: false })
            .await?;
        create!(CompanyProduct::factory().for_product(&bolt) {
            company_id: s.alpha.id,
            purchase_unit_id: Some(box_of_10.id),
        })
        .await?;
        Ok(())
    })
    .await?;

    let found = stocked_search(&app, &s.alpha_user, "hex").await;
    let skus: Vec<&str> = found
        .iter()
        .filter_map(|option| option["description"].as_str())
        .collect();
    assert_eq!(skus, ["HB-1", "HB-BH"], "by name: Hex bolt, then Hex bolt Beta-hidden");

    // Each option carries what the dialogs need: the stock unit and the unit Receive starts with.
    let option = found
        .iter()
        .find(|option| option["value"] == bolt.id)
        .expect("the bolt");
    assert_eq!(
        *option,
        json!({
            "value": bolt.id, "label": "Hex bolt", "description": "HB-1",
            "unitCategoryId": UnitCategory::COUNT, "stockUnitId": Unit::PCS, "stockUnit": "pcs",
            "purchaseUnitId": box_of_10.id,
        })
    );
    let other = found
        .iter()
        .find(|option| option["value"] == hidden_in_beta.id)
        .expect("the other bolt");
    assert_eq!(other["purchaseUnitId"], json!(hidden_in_beta.purchase_unit_id));

    // A dialog asks for one product's units by id; a hidden one is not given.
    let by_id = |id: i64| format!("/alpha/products/search?stocked=1&id={id}&q=");
    for (id, expected) in [(bolt.id, 1), (hidden.id, 0), (archived.id, 0)] {
        let response = app
            .get(by_id(id))
            .acting_as(&s.alpha_user)
            .header("accept", "application/json")
            .await;
        let options = response.assert_ok().json();
        assert_eq!(options.as_array().map(Vec::len), Some(expected), "product {id}");
    }

    // Without `stocked`, the service is found as before, with only the id, name and SKU.
    let response = app
        .get("/alpha/products/search?q=fitting")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await;
    let plain = response.assert_ok().json();
    assert_eq!(plain.as_array().map(Vec::len), Some(1));
    assert!(plain[0].get("stockUnit").is_none());

    Ok(())
}

#[laravel::test]
async fn a_manual_receipt_needs_a_note(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    let body = |note: Value| {
        json!({
            "product_id": bolt.id, "to_location_id": stock.id, "quantity": "1", "unit_price": "1", "note": note,
        })
    };

    let mut without = body(Value::Null);
    without.as_object_mut().expect("an object").remove("note");
    post(&app, &s.alpha_user, "/alpha/stock/receipts", without)
        .await
        .assert_invalid(&["note"]);
    for note in [json!(null), json!(""), json!("  ")] {
        post(&app, &s.alpha_user, "/alpha/stock/receipts", body(note))
            .await
            .assert_invalid(&["note"]);
    }
    assert!(moves_of(&bolt).await?.is_empty());

    // The note is kept trimmed.
    post(
        &app,
        &s.alpha_user,
        "/alpha/stock/receipts",
        body(json!("  Found in the van  ")),
    )
    .await
    .assert_redirect();
    assert_eq!(moves_of(&bolt).await?[0].note.as_deref(), Some("Found in the van"));

    Ok(())
}

#[laravel::test]
async fn a_manual_receipt_needs_adjust_stock_even_with_receive_stock(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    let receipt = json!({ "product_id": bolt.id, "to_location_id": stock.id, "note": "Delivery", "quantity": "1" });
    // Inventory: User holds `stock-movements:create`, and a manager's Adjust is taken away here.
    let clerk = member(&s.alpha, "Cleo Clerk", "cleo@test.test", &["inventory_user"]).await?;
    let manager = member(&s.alpha, "Max Manager", "max@test.test", &["inventory_manager"]).await?;
    override_access(&s.alpha, &manager, &[(Permission::StockMovementsAdjust, false)]).await?;

    for user in [&clerk, &manager] {
        post(&app, user, "/alpha/stock/receipts", receipt.clone())
            .await
            .assert_status(403);
        let response = app.get("/alpha/stock").acting_as(user).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(page.prop("can.receive"), Some(&json!(false)), "{}", user.name);
    }
    assert!(moves_of(&bolt).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn adjust_stock_alone_may_receive_manually_and_still_needs_a_note(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    let user = member(&s.alpha, "Ada Adjuster", "ada@test.test", &["inventory_user"]).await?;
    override_access(
        &s.alpha,
        &user,
        &[
            (Permission::StockMovementsAdjust, true),
            (Permission::StockMovementsCreate, false),
        ],
    )
    .await?;
    let body = |note: &str| json!({ "product_id": bolt.id, "to_location_id": stock.id, "note": note, "quantity": "2" });

    post(&app, &user, "/alpha/stock/receipts", body(" "))
        .await
        .assert_invalid(&["note"]);
    assert!(moves_of(&bolt).await?.is_empty());

    post(&app, &user, "/alpha/stock/receipts", body("Sample from the supplier"))
        .await
        .assert_redirect();
    let moves = moves_of(&bolt).await?;
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0].note.as_deref(), Some("Sample from the supplier"));
    assert_eq!(on_hand(stock.id, &bolt).await?, d("2"));

    let response = app.get("/alpha/stock").acting_as(&user).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("can.receive"), Some(&json!(true)));

    Ok(())
}

#[laravel::test]
async fn archived_or_hidden_products_are_not_received_but_their_stock_still_moves(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let stock = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    let mut archived = product(&s.alpha, "Old bolt", "OB-1").await?;
    let hidden = product(&s.alpha, "Hidden bolt", "HB-1").await?;
    receive(&s.alpha, &archived, &stock, "5", "1.00").await?;
    receive(&s.alpha, &hidden, &stock, "5", "1.00").await?;
    app::audit::transaction(async || {
        update!(archived { active: false }).await?;
        let mut settings = CompanyProduct::for_company(s.alpha.id, hidden.id)
            .await?
            .expect("settings");
        update!(settings { active: false }).await?;
        Ok(())
    })
    .await?;

    for (product, message) in [
        (&archived, "Old bolt is archived."),
        (&hidden, "Hidden bolt is hidden in this company."),
    ] {
        let response = post(
            &app,
            &s.alpha_user,
            "/alpha/stock/receipts",
            json!({
                "product_id": product.id, "to_location_id": stock.id, "quantity": "1", "unit_price": "1",
                "note": "Delivery",
            }),
        )
        .await;
        response.assert_invalid(&["product_id"]);
        assert_eq!(response.json()["errors"]["product_id"][0], message);

        // Leftover stock can still be moved, counted and removed.
        post(
            &app,
            &s.alpha_user,
            "/alpha/stock/transfers",
            json!({ "product_id": product.id, "from_location_id": stock.id, "to_location_id": shelf.id, "quantity": "2" }),
        )
        .await
        .assert_redirect();
        post(
            &app,
            &s.alpha_user,
            "/alpha/stock/adjustments",
            json!({
                "product_id": product.id, "location_id": stock.id, "direction": "remove", "quantity": "3",
                "reason": "scrap",
            }),
        )
        .await
        .assert_redirect();
        assert_eq!(on_hand(stock.id, product).await?, d("0"));
        assert_eq!(on_hand(shelf.id, product).await?, d("2"));
    }

    Ok(())
}

#[laravel::test]
async fn a_cost_too_large_per_stock_unit_reads_as_a_price_error(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let stock = main_location(&s.alpha).await?;
    let flour = create!(Product::factory() {
        name: "Flour",
        sku: "FL-1",
        owner_company: &s.alpha,
        unit_category_id: UnitCategory::WEIGHT,
        stock_unit_id: Unit::KG,
        purchase_unit_id: Unit::KG,
    })
    .await?;
    let gram =
        create!(Unit::factory() { name: "g", unit_category_id: UnitCategory::WEIGHT, factor: d("0.001") }).await?;

    let response = post(
        &app,
        &s.alpha_user,
        "/alpha/stock/receipts",
        json!({
            "product_id": flour.id, "to_location_id": stock.id, "quantity": "1000", "unit_id": gram.id,
            "unit_price": "9999999999", "note": "Delivery",
        }),
    )
    .await;
    response.assert_invalid(&["unit_price"]);
    assert_eq!(
        response.json()["errors"]["unit_price"][0],
        "That price is too large per kg."
    );
    assert!(response.json()["errors"].get("unit_cost").is_none());

    Ok(())
}
