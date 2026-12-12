//! Sprint 15 slice 3, the Receive page and the receipt page: `receipts::create`, `store` and
//! `show`, with permissions, company isolation, PO states, field errors on the page's rows, and no
//! prices or costs in the props.

use crate::support::{
    TwoCompanies, approved_po, assert_cannot_reach, location, main_location, main_warehouse, member_in, po_line,
    po_lines, product, purchase_order, receive_po, set_po_state, supplier, two_companies,
};
use app::audit;
use app::models::{
    Group, GroupPermission, GroupUser, Partner, PoState, Product, ProductType, PurchaseOrder, Receipt, Unit, User,
};
use laravel::model::{create, joined, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// Alpha and Beta, a receiver in each (Inventory: User, the default group that receives), Acme
/// Supply, a Hex bolt M8 counted in pcs and a "Box of 100" unit.
struct Setup {
    s: TwoCompanies,
    receiver: User,
    beta_receiver: User,
    acme: Partner,
    bolt: Product,
    box_of_100: Unit,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    audit::act_as(&s.alpha_user);
    let receiver = member_in(&s.alpha, "Rae Receiver", "rae@receiver.test", &["inventory_user"]).await?;
    let beta_receiver = member_in(&s.beta, "Bo Receiver", "bo@receiver.test", &["inventory_user"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    Ok(Setup {
        s,
        receiver,
        beta_receiver,
        acme,
        bolt,
        box_of_100,
    })
}

/// An approved Alpha PO for 10 Hex bolts at 12.00 and 5 Box of 100 at 250.00.
async fn order(w: &Setup) -> laravel::Result<PurchaseOrder> {
    approved_po(
        &w.s.alpha,
        &w.acme,
        &w.s.alpha_user,
        vec![
            po_line(&w.bolt, "10", "12"),
            po_line(&w.bolt, "5", "250").in_unit(w.box_of_100.id),
        ],
    )
    .await
}

/// The Receive form for the PO's lines in page order, with these quantities (`None`: left empty),
/// as a page opened now sends it (each line's received quantity as it stands).
async fn form(company: &app::models::Company, order: &PurchaseOrder, quantities: &[Option<&str>]) -> Value {
    let lines: Vec<Value> = po_lines(order)
        .await
        .expect("lines")
        .iter()
        .zip(quantities)
        .map(|(line, quantity)| json!({ "id": line.id, "quantity": quantity, "received": line.received_quantity }))
        .collect();
    let stock = main_location(company).await.expect("the main location");
    json!({ "location_id": stock.id, "supplier_reference": null, "notes": null, "lines": lines })
}

/// The Receive form built from the Receive page `user` opens now, with these quantities: what the
/// browser sends, including each line's received quantity as the page showed it.
async fn form_from_page(app: &Application, user: &User, order: &PurchaseOrder, quantities: &[Option<&str>]) -> Value {
    let response = app.get(page_url("alpha", order)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let lines: Vec<Value> = page
        .prop("order.lines")
        .and_then(Value::as_array)
        .expect("lines")
        .iter()
        .zip(quantities)
        .map(|(line, quantity)| json!({ "id": line["id"], "quantity": quantity, "received": line["received"] }))
        .collect();
    json!({
        "location_id": page.prop("defaultLocationId").expect("a location"),
        "supplier_reference": null,
        "notes": null,
        "lines": lines,
    })
}

fn receive_url(company: &str, order: &PurchaseOrder) -> String {
    format!("/{company}/purchase-orders/{}/receipts", order.id)
}

fn page_url(company: &str, order: &PurchaseOrder) -> String {
    format!("{}/create", receive_url(company, order))
}

async fn latest_receipt(company_id: i64) -> laravel::Result<Receipt> {
    Receipt::query()
        .filter(Receipt::company_id.eq(company_id))
        .order_by(Receipt::id.desc())
        .first_or_fail()
        .await
}

async fn reload(order: &PurchaseOrder) -> PurchaseOrder {
    PurchaseOrder::find_or_fail(order.id).await.expect("the PO")
}

/// A group in `company` with exactly these permissions, and `user` in it.
async fn custom_group(company_id: i64, permissions: &[&str], user: &User) -> laravel::Result<()> {
    let group = create!(Group {
        company_id: company_id,
        name: "Custom",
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
        .attach((user, joined!(GroupUser { company_id: company_id })))
        .await
}

fn first_error(response: &laravel::testing::TestResponse, field: &str) -> String {
    response.json()["errors"][field][0]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// Fails when the props name a price, a cost or a total in a key, or carry one of the PO's amounts
/// (250.00 and 12.00 a unit, 1370.00 in all) as a value. Ids and times are skipped: their digits
/// can hold "250" by chance.
fn assert_no_prices(props: &Value) {
    match props {
        Value::Object(fields) => {
            for (key, value) in fields {
                let lower = key.to_lowercase();
                for word in ["price", "cost", "total"] {
                    assert!(!lower.contains(word), "{key} in {props}");
                }
                if key != "id" && key != "receivedAt" {
                    assert_no_prices(value);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(assert_no_prices),
        Value::String(text) => {
            for amount in ["250", "12.0000", "1370"] {
                assert!(!text.contains(amount), "{amount} in {text:?}");
            }
        }
        Value::Number(number) => {
            for amount in ["250", "1370"] {
                assert!(!number.to_string().contains(amount), "{amount} in {number}");
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// The Receive page and receiving through it
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_receive_page_shows_each_line_and_the_main_location(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let mut alpha = w.s.alpha.clone();
    audit::transaction(async || {
        update!(alpha {
            receipt_tolerance: d("2")
        })
        .await?;
        Ok(())
    })
    .await?;
    let order = order(&w).await?;
    receive_po(&w.s.alpha, &order, &["4", ""]).await?;
    let stock = main_location(&w.s.alpha).await?;
    let warehouse = main_warehouse(&w.s.alpha).await?;
    location(&w.s.alpha, &warehouse, "Shelf A").await?;
    let mut archived = location(&w.s.alpha, &warehouse, "Old shelf").await?;
    audit::transaction(async || {
        update!(archived { active: false }).await?;
        Ok(())
    })
    .await?;

    let response = app.get(page_url("alpha", &order)).acting_as(&w.receiver).await;
    let page = response.assert_ok().assert_inertia();
    page.component("receipts/Form");
    assert_eq!(page.prop("order.number"), Some(&json!(order.number)));
    assert_eq!(page.prop("order.supplier"), Some(&json!("Acme Supply")));
    assert_eq!(page.prop("defaultLocationId"), Some(&json!(stock.id)));
    let names: Vec<&str> = page
        .prop("locations")
        .and_then(Value::as_array)
        .expect("locations")
        .iter()
        .filter_map(|location| location["name"].as_str())
        .collect();
    assert!(
        names.contains(&"WH/Stock") && names.contains(&"WH/Shelf A"),
        "{names:?}"
    );
    assert!(!names.iter().any(|name| name.contains("Old shelf")), "{names:?}");

    let lines = page.prop("order.lines").and_then(Value::as_array).expect("lines");
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["product"], "[BOLT-M8] Hex bolt M8");
    assert_eq!(lines[0]["isService"], false);
    assert_eq!(lines[0]["ordered"], "10.000");
    assert_eq!(lines[0]["received"], "4.000");
    assert_eq!(lines[0]["remaining"], "6.000");
    assert_eq!(lines[0]["maximum"], "10.200");
    assert_eq!(lines[0]["receivable"], "6.200");
    assert_eq!(lines[0]["unitName"], "pcs");
    assert_eq!(lines[1]["remaining"], "5.000");
    assert_eq!(lines[1]["maximum"], "5.100");
    assert_eq!(lines[1]["unitName"], "Box of 100");
    Ok(())
}

#[laravel::test]
async fn receiving_part_then_the_rest_opens_each_receipt(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let url = receive_url("alpha", &order);

    let mut body = form(&w.s.alpha, &order, &[Some("6"), None]).await;
    body["supplier_reference"] = json!("DR-1042");
    body["notes"] = json!("Two boxes dented");
    let response = app.post(&url).acting_as(&w.receiver).json(body).await;
    let first = latest_receipt(w.s.alpha.id).await?;
    response.assert_redirect_to(format!("/alpha/receipts/{}", first.id));
    assert_eq!(first.number, "RCPT2600001");
    assert_eq!(first.received_by, Some(w.receiver.id));
    assert_eq!(first.supplier_reference.as_deref(), Some("DR-1042"));
    assert_eq!(first.notes.as_deref(), Some("Two boxes dented"));
    assert_eq!(reload(&order).await.state, PoState::PartiallyReceived);

    let body = form(&w.s.alpha, &order, &[Some("4.000"), Some("5")]).await;
    app.post(&url).acting_as(&w.receiver).json(body).await.assert_redirect();
    let second = latest_receipt(w.s.alpha.id).await?;
    assert_eq!(second.number, "RCPT2600002");
    assert_eq!(reload(&order).await.state, PoState::Received);
    let received: Vec<Decimal> = po_lines(&order)
        .await?
        .into_iter()
        .map(|line| line.received_quantity)
        .collect();
    assert_eq!(received, vec![d("10"), d("5")]);

    // The PO takes nothing more: its Receive page goes back to the PO.
    app.get(format!("{url}/create"))
        .acting_as(&w.receiver)
        .await
        .assert_redirect_to(format!("/alpha/purchase-orders/{}", order.id));
    Ok(())
}

#[laravel::test]
async fn the_receipt_page_shows_quantities_in_both_units(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let mut service = product(&w.s.alpha, "Installation", "SVC-1").await?;
    audit::transaction(async || {
        update!(service {
            product_type: ProductType::Service
        })
        .await
    })
    .await?;
    let with_service = approved_po(
        &w.s.alpha,
        &w.acme,
        &w.s.alpha_user,
        vec![po_line(&service, "1", "500")],
    )
    .await?;
    let body = form(&w.s.alpha, &order, &[Some("2"), Some("5")]).await;
    app.post(receive_url("alpha", &order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_redirect();
    let receipt = latest_receipt(w.s.alpha.id).await?;

    let response = app
        .get(format!("/alpha/receipts/{}", receipt.id))
        .acting_as(&w.receiver)
        .await;
    let page = response.assert_ok().assert_inertia();
    page.component("receipts/Show");
    assert_eq!(page.prop("receipt.number"), Some(&json!("RCPT2600001")));
    assert_eq!(
        page.prop("receipt.purchaseOrder"),
        Some(&json!({ "id": order.id, "number": order.number }))
    );
    assert_eq!(page.prop("receipt.supplier"), Some(&json!("Acme Supply")));
    assert_eq!(page.prop("receipt.location"), Some(&json!("WH/Stock")));
    assert_eq!(page.prop("receipt.receivedBy"), Some(&json!("Rae Receiver")));
    let lines = page.prop("receipt.lines").and_then(Value::as_array).expect("lines");
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["product"], "[BOLT-M8] Hex bolt M8");
    assert_eq!(
        (&lines[0]["quantity"], &lines[0]["unitName"]),
        (&json!("2.000"), &json!("pcs"))
    );
    assert_eq!(
        (&lines[1]["quantity"], &lines[1]["unitName"]),
        (&json!("5.000"), &json!("Box of 100"))
    );
    assert_eq!(
        (&lines[1]["stockQuantity"], &lines[1]["stockUnitName"]),
        (&json!("500.000"), &json!("pcs"))
    );

    // A Service line has no stock quantity, and the Receive page says it's a service.
    let page_response = app.get(page_url("alpha", &with_service)).acting_as(&w.receiver).await;
    let receive_page = page_response.assert_ok().assert_inertia();
    assert_eq!(receive_page.prop("order.lines.0.isService"), Some(&json!(true)));
    let body = form(&w.s.alpha, &with_service, &[Some("1")]).await;
    app.post(receive_url("alpha", &with_service))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_redirect();
    let service_receipt = latest_receipt(w.s.alpha.id).await?;
    let response = app
        .get(format!("/alpha/receipts/{}", service_receipt.id))
        .acting_as(&w.receiver)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("receipt.lines.0.stockQuantity"), Some(&Value::Null));
    assert_eq!(page.prop("receipt.lines.0.stockUnitName"), Some(&Value::Null));
    Ok(())
}

#[laravel::test]
async fn neither_page_carries_prices_or_costs(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let response = app.get(page_url("alpha", &order)).acting_as(&w.receiver).await;
    let page = response.assert_ok().assert_inertia();
    assert_no_prices(page.prop("order").expect("order"));
    assert_no_prices(page.prop("locations").expect("locations"));

    let receipt = receive_po(&w.s.alpha, &order, &["10", "5"]).await?;
    let response = app
        .get(format!("/alpha/receipts/{}", receipt.id))
        .acting_as(&w.receiver)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_no_prices(page.prop("receipt").expect("receipt"));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Refusals and field errors
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn errors_land_on_the_pages_rows(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let url = receive_url("alpha", &order);

    // Over the cap on the second row.
    let body = form(&w.s.alpha, &order, &[Some("1"), Some("6")]).await;
    let response = app.post(&url).acting_as(&w.receiver).json(body).await;
    response.assert_invalid(&["lines.1.quantity"]);
    assert_eq!(
        first_error(&response, "lines.1.quantity"),
        "At most 5 Box of 100 can be received (5 Box of 100 ordered)."
    );

    // Four decimals on the first row: refused by the form's rules.
    let body = form(&w.s.alpha, &order, &[Some("1.0001"), None]).await;
    app.post(&url)
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_invalid(&["lines.0.quantity"]);

    // Nothing typed.
    for quantities in [[None, None], [Some("0"), Some("0.000")]] {
        let body = form(&w.s.alpha, &order, &quantities).await;
        let response = app.post(&url).acting_as(&w.receiver).json(body).await;
        response.assert_invalid(&["lines"]);
        assert_eq!(
            first_error(&response, "lines"),
            "Enter a quantity on at least one line."
        );
    }

    // Another company's location.
    let mut body = form(&w.s.alpha, &order, &[Some("1"), None]).await;
    body["location_id"] = json!(main_location(&w.s.beta).await?.id);
    app.post(&url)
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_invalid(&["location_id"]);

    assert_eq!(Receipt::query().count().await?, 0);
    assert_eq!(reload(&order).await.state, PoState::Approved);
    Ok(())
}

#[laravel::test]
async fn a_long_reference_or_notes_are_refused(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let url = receive_url("alpha", &order);

    let mut body = form(&w.s.alpha, &order, &[Some("1"), None]).await;
    body["supplier_reference"] = json!("R".repeat(65));
    app.post(&url)
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_invalid(&["supplier_reference"]);

    let mut body = form(&w.s.alpha, &order, &[Some("1"), None]).await;
    body["notes"] = json!("n".repeat(5001));
    app.post(&url)
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_invalid(&["notes"]);

    // At the limits, both are kept.
    let mut body = form(&w.s.alpha, &order, &[Some("1"), None]).await;
    body["supplier_reference"] = json!("R".repeat(64));
    body["notes"] = json!("n".repeat(5000));
    app.post(&url).acting_as(&w.receiver).json(body).await.assert_redirect();
    assert_eq!(Receipt::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn pos_that_cant_be_received_are_refused(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    for state in [
        PoState::Draft,
        PoState::ToApprove,
        PoState::Cancelled,
        PoState::Received,
    ] {
        let draft = purchase_order(&w.s.alpha, &w.acme, &w.s.alpha_user, vec![po_line(&w.bolt, "10", "12")]).await?;
        let order = set_po_state(&draft, state).await?;
        app.get(page_url("alpha", &order))
            .acting_as(&w.receiver)
            .await
            .assert_redirect_to(format!("/alpha/purchase-orders/{}", order.id));
        if state == PoState::Received {
            app.get(page_url("alpha", &order))
                .acting_as(&w.receiver)
                .follow_redirects()
                .await
                .assert_ok()
                .assert_inertia()
                .component("purchase-orders/Form")
                .flash("error", format!("{} is already received.", order.number));
        }

        let body = form(&w.s.alpha, &order, &[Some("1")]).await;
        app.post(receive_url("alpha", &order))
            .acting_as(&w.receiver)
            .json(body)
            .await
            .assert_invalid(&["state"]);
    }
    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Permissions and isolation
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn receiving_needs_receive_and_view(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let buyer = member_in(&w.s.alpha, "Pat Buyer", "pat@buyer.test", &["purchase_user"]).await?;
    let only_receive = member_in(&w.s.alpha, "Ola Receive", "ola@receive.test", &[]).await?;
    custom_group(w.s.alpha.id, &["purchase-orders:receive"], &only_receive).await?;

    for user in [&buyer, &only_receive] {
        app.get(page_url("alpha", &order))
            .acting_as(user)
            .await
            .assert_forbidden();
        let body = form(&w.s.alpha, &order, &[Some("1"), None]).await;
        app.post(receive_url("alpha", &order))
            .acting_as(user)
            .json(body)
            .await
            .assert_forbidden();
    }
    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn the_receipt_page_needs_view(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let receipt = receive_po(&w.s.alpha, &order, &["1", ""]).await?;
    let url = format!("/alpha/receipts/{}", receipt.id);
    let stock_only = member_in(&w.s.alpha, "Sam Stock", "sam@stock.test", &[]).await?;
    custom_group(
        w.s.alpha.id,
        &["stock-levels:view", "purchase-orders:receive"],
        &stock_only,
    )
    .await?;
    let viewer = member_in(&w.s.alpha, "Vi Viewer", "vi@viewer.test", &[]).await?;
    custom_group(w.s.alpha.id, &["purchase-orders:view"], &viewer).await?;

    app.get(&url).acting_as(&stock_only).await.assert_forbidden();
    app.get(&url).acting_as(&viewer).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn another_companys_pos_and_receipts_stay_out_of_reach(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let alpha_order = order(&w).await?;
    let beta_order = approved_po(&w.s.beta, &w.acme, &w.s.beta_user, vec![po_line(&w.bolt, "3", "12")]).await?;
    let beta_receipt = receive_po(&w.s.beta, &beta_order, &["1"]).await?;

    // An Alpha-only receiver on Beta's routes.
    for url in [
        page_url("beta", &beta_order),
        format!("/beta/receipts/{}", beta_receipt.id),
    ] {
        app.get(&url).acting_as(&w.receiver).await.assert_forbidden();
    }
    let body = form(&w.s.beta, &beta_order, &[Some("1")]).await;
    app.post(receive_url("beta", &beta_order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_forbidden();

    // Beta's PO and receipt through Alpha's URLs.
    assert_cannot_reach(&app, &w.receiver, &page_url("alpha", &beta_order)).await;
    app.get(page_url("alpha", &beta_order))
        .acting_as(&w.receiver)
        .await
        .assert_not_found();
    app.get(format!("/alpha/receipts/{}", beta_receipt.id))
        .acting_as(&w.receiver)
        .await
        .assert_not_found();
    let body = form(&w.s.beta, &beta_order, &[Some("1")]).await;
    app.post(receive_url("alpha", &beta_order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_not_found();

    // Beta's PO lines on Alpha's PO are refused on their rows.
    let mut body = form(&w.s.alpha, &alpha_order, &[Some("1"), None]).await;
    body["lines"][1]["id"] = json!(po_lines(&beta_order).await?[0].id);
    body["lines"][1]["quantity"] = json!("1");
    app.post(receive_url("alpha", &alpha_order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_invalid(&["lines.1.quantity"]);

    // Beta's own receiver still works in Beta.
    app.get(format!("/beta/receipts/{}", beta_receipt.id))
        .acting_as(&w.beta_receiver)
        .await
        .assert_ok();
    assert_eq!(beta_receipt.number, "RCPT2600001");
    assert_eq!(Receipt::query().count().await?, 1);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The same delivery received twice (review fix, 2026-12-12)
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_stale_receive_page_is_refused_and_writes_nothing(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let url = receive_url("alpha", &order);
    let opened = form_from_page(&app, &w.receiver, &order, &[Some("6"), None]).await;

    // Someone else receives against the PO meanwhile.
    receive_po(&w.s.alpha, &order, &["6", ""]).await?;

    let response = app.post(&url).acting_as(&w.receiver).json(opened).await;
    response.assert_invalid(&["state"]);
    assert_eq!(
        first_error(&response, "state"),
        format!(
            "Someone received against {} since you opened this page. Reload to see it.",
            order.number
        )
    );
    assert_eq!(Receipt::query().count().await?, 1);
    let received: Vec<Decimal> = po_lines(&order)
        .await?
        .into_iter()
        .map(|line| line.received_quantity)
        .collect();
    assert_eq!(received, vec![d("6"), d("0")]);
    Ok(())
}

#[laravel::test]
async fn the_same_page_posted_twice_makes_one_receipt(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let url = receive_url("alpha", &order);
    let opened = form_from_page(&app, &w.receiver, &order, &[Some("4"), Some("1")]).await;

    // The page is current: it receives.
    app.post(&url)
        .acting_as(&w.receiver)
        .json(opened.clone())
        .await
        .assert_redirect();
    // Sent again (a Back-restored page, or a retry of a post the server already saved): refused.
    app.post(&url)
        .acting_as(&w.receiver)
        .json(opened)
        .await
        .assert_invalid(&["state"]);
    assert_eq!(Receipt::query().count().await?, 1);

    // A page opened after the first receipt receives the next delivery.
    let reopened = form_from_page(&app, &w.receiver, &order, &[Some("4"), None]).await;
    assert_eq!(reopened["lines"][0]["received"], "4.000");
    app.post(&url)
        .acting_as(&w.receiver)
        .json(reopened)
        .await
        .assert_redirect();
    let received: Vec<Decimal> = po_lines(&order)
        .await?
        .into_iter()
        .map(|line| line.received_quantity)
        .collect();
    assert_eq!(received, vec![d("8"), d("1")]);
    assert_eq!(Receipt::query().count().await?, 2);
    Ok(())
}

#[laravel::test]
async fn the_received_quantities_seen_are_required(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let mut body = form(&w.s.alpha, &order, &[Some("1"), None]).await;
    body["lines"][0].as_object_mut().expect("a line").remove("received");
    app.post(receive_url("alpha", &order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_invalid(&["lines.0.received"]);
    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn the_31st_receive_in_a_minute_gets_429(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let url = receive_url("alpha", &order);
    // Nothing typed: refused by the engine, but each post still counts.
    let body = form(&w.s.alpha, &order, &[None, None]).await;
    app.freeze_time();
    for _ in 0..30 {
        app.post(&url)
            .acting_as(&w.receiver)
            .json(body.clone())
            .await
            .assert_invalid(&["lines"]);
    }
    app.post(&url)
        .acting_as(&w.receiver)
        .json(body.clone())
        .await
        .assert_status(429);
    // Another receiver has their own count.
    let other = member_in(&w.s.alpha, "Ike Receiver", "ike@receiver.test", &["inventory_user"]).await?;
    app.post(&url)
        .acting_as(&other)
        .json(body)
        .await
        .assert_invalid(&["lines"]);
    Ok(())
}
