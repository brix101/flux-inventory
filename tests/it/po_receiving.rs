//! Sprint 15 slice 6, receiving from the PO page: the Receive ability, the Received column, the
//! Receipts fact and No backorder (`purchase_order_closures`), with isolation, permissions and
//! history.

use crate::support::{
    TwoCompanies, approved_po, entries, member_in, po_line, product, purchase_order, put_in_groups, receive_po,
    set_po_state, supplier, two_companies,
};
use app::audit::{self, FieldChange};
use app::models::{Partner, PoState, Product, PurchaseOrder, Unit};
use app::purchasing;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Two companies, Acme Supply and a Hex bolt M8 counted in pcs; Alpha's member is a Purchase
/// manager (edit, receive, cancel) and writes the entries.
struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["purchase_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["purchase_manager"]).await?;
    audit::act_as(&s.alpha_user);
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    Ok(Setup { s, acme, bolt })
}

fn page_url(order: &PurchaseOrder) -> String {
    format!("/alpha/purchase-orders/{}", order.id)
}

fn closure_url(code: &str, order: &PurchaseOrder) -> String {
    format!("/{code}/purchase-orders/{}/closure", order.id)
}

async fn reload(order: &PurchaseOrder) -> PurchaseOrder {
    PurchaseOrder::find_or_fail(order.id).await.expect("the PO")
}

async fn page_props(app: &Application, user: &app::models::User, order: &PurchaseOrder) -> Value {
    let response = app.get(page_url(order)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    json!({
        "order": page.prop("order").cloned().unwrap_or(Value::Null),
        "can": page.prop("can").cloned().unwrap_or(Value::Null),
    })
}

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old: old.map(str::to_owned),
        new: new.map(str::to_owned),
    }
}

// ---------------------------------------------------------------------------------------------
// No backorder
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn no_backorder_after_6_of_10_receives_the_po_and_drops_the_forecast(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    receive_po(&s.alpha, &order, &["6"]).await?;
    assert_eq!(purchasing::still_to_receive(s.alpha.id, &bolt).await?, Decimal::from(4));

    app.post(closure_url("alpha", &order))
        .acting_as(&s.alpha_user)
        .from(&page_url(&order))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .component("purchase-orders/Form")
        .flash(
            "toast",
            format!("Purchase order {} received, with no backorder.", order.number),
        )
        .equals("order.state", "received")
        .equals("order.closedBy", "Mia Member")
        .equals("order.backorder", json!([]));

    let closed = reload(&order).await;
    assert_eq!(closed.state, PoState::Received);
    assert_eq!(closed.closed_by, Some(s.alpha_user.id));
    assert!(closed.closed_at.is_some());
    assert!(purchasing::still_to_receive(s.alpha.id, &bolt).await?.is_zero());
    Ok(())
}

#[laravel::test]
async fn no_backorder_writes_a_po_closed_entry(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&bolt, "10", "250").in_unit(box_of_100.id),
            po_line(&washer, "5", "1"),
        ],
    )
    .await?;
    receive_po(&s.alpha, &order, &["6", "5"]).await?;

    app.post(closure_url("alpha", &order))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();

    let closed: Vec<_> = entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await?
        .into_iter()
        .filter(|entry| entry.event == "po.closed")
        .collect();
    assert_eq!(closed.len(), 1);
    assert_eq!(
        closed[0].changes.0,
        vec![
            change("State", Some("Partially received"), Some("Received")),
            change("Not received", None, Some("Hex bolt M8: 4 Box of 100")),
        ]
    );
    assert_eq!(closed[0].user_id, Some(s.alpha_user.id));
    Ok(())
}

#[laravel::test]
async fn no_backorder_needs_purchase_orders_edit(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    receive_po(&s.alpha, &order, &["6"]).await?;
    // Inventory: User views and receives POs, but doesn't edit them.
    let receiver = member_in(&s.alpha, "Rae Receiver", "rae@receiver.test", &["inventory_user"]).await?;

    app.post(closure_url("alpha", &order))
        .acting_as(&receiver)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert_eq!(reload(&order).await.state, PoState::PartiallyReceived);

    let buyer = member_in(&s.alpha, "Bo Buyer", "bo@buyer.test", &["purchase_user"]).await?;
    app.post(closure_url("alpha", &order))
        .acting_as(&buyer)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(reload(&order).await.state, PoState::Received);
    Ok(())
}

#[laravel::test]
async fn no_backorder_stays_in_its_company(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "10", "1")]).await?;
    receive_po(&s.beta, &beta_order, &["6"]).await?;

    // Beta's PO through Alpha's URL.
    app.post(closure_url("alpha", &beta_order))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_not_found();
    // An Alpha-only user on Beta's URL.
    app.post(closure_url("beta", &beta_order))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_forbidden();

    assert_eq!(reload(&beta_order).await.state, PoState::PartiallyReceived);
    assert_eq!(purchasing::still_to_receive(s.beta.id, &bolt).await?, Decimal::from(4));
    Ok(())
}

#[laravel::test]
async fn no_backorder_refuses_a_po_with_nothing_received(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;

    app.post(closure_url("alpha", &order))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_invalid(&["state"])
        .assert_json_path(
            "errors.state.0",
            json!(format!("{} has received nothing yet. Cancel it instead.", order.number)),
        );
    assert_eq!(reload(&order).await.state, PoState::Approved);
    Ok(())
}

#[laravel::test]
async fn no_backorder_refuses_a_draft_or_received_po(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let draft = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    let received = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    receive_po(&s.alpha, &received, &["10"]).await?;
    let waiting = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "1")]).await?;
    let waiting = set_po_state(&waiting, PoState::ToApprove).await?;
    let cancelled = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "1")]).await?;
    let cancelled = set_po_state(&cancelled, PoState::Cancelled).await?;

    for (order, state) in [
        (&draft, PoState::Draft),
        (&received, PoState::Received),
        (&waiting, PoState::ToApprove),
        (&cancelled, PoState::Cancelled),
    ] {
        app.post(closure_url("alpha", order))
            .acting_as(&s.alpha_user)
            .json(json!({}))
            .await
            .assert_invalid(&["state"]);
        let after = reload(order).await;
        assert_eq!(after.state, state);
        assert_eq!(after.closed_by, None);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Page props
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_page_shows_receipts_received_quantities_and_the_backorder(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&bolt, "10", "250").in_unit(box_of_100.id),
            po_line(&washer, "5", "1"),
        ],
    )
    .await?;

    // Approved, nothing received yet: the column shows, no receipts, no backorder.
    let props = page_props(&app, &s.alpha_user, &order).await;
    assert_eq!(props["order"]["received"], true);
    assert_eq!(props["order"]["receipts"], json!([]));
    assert_eq!(props["order"]["backorder"], json!([]));
    assert_eq!(props["order"]["lines"][0]["receivedQuantity"], "0.000");
    assert_eq!(props["can"]["receive"], true);

    let first = receive_po(&s.alpha, &order, &["4", "5"]).await?;
    let second = receive_po(&s.alpha, &order, &["2", ""]).await?;

    let props = page_props(&app, &s.alpha_user, &order).await;
    assert_eq!(props["order"]["state"], "partially_received");
    assert_eq!(props["order"]["lines"][0]["receivedQuantity"], "6.000");
    assert_eq!(props["order"]["lines"][1]["receivedQuantity"], "5.000");
    let receipts = props["order"]["receipts"].as_array().expect("receipts");
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0]["id"], first.id);
    assert_eq!(receipts[0]["number"], first.number.as_str());
    assert!(receipts[0]["receivedAt"].is_string());
    assert_eq!(receipts[1]["number"], second.number.as_str());
    assert_eq!(
        props["order"]["backorder"],
        json!([{ "product": "Hex bolt M8", "quantity": "4.000", "unitName": "Box of 100" }])
    );
    assert_eq!(props["can"]["receive"], true);
    Ok(())
}

#[laravel::test]
async fn the_page_carries_only_this_companys_receipts(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "10", "1")]).await?;
    let mine = receive_po(&s.alpha, &order, &["1"]).await?;
    receive_po(&s.beta, &beta_order, &["1"]).await?;

    let props = page_props(&app, &s.alpha_user, &order).await;
    let receipts = props["order"]["receipts"].as_array().expect("receipts");
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0]["id"], mine.id);
    Ok(())
}

#[laravel::test]
async fn receive_is_offered_only_with_the_permission_on_an_open_po(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let buyer = member_in(&s.alpha, "Bo Buyer", "bo@buyer.test", &["purchase_user"]).await?;
    let receiver = member_in(&s.alpha, "Rae Receiver", "rae@receiver.test", &["inventory_user"]).await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;

    // Purchase: User edits POs but doesn't receive them.
    assert_eq!(page_props(&app, &buyer, &order).await["can"]["receive"], false);
    assert_eq!(page_props(&app, &receiver, &order).await["can"]["receive"], true);

    // Partially received: still open.
    receive_po(&s.alpha, &order, &["6"]).await?;
    assert_eq!(page_props(&app, &receiver, &order).await["can"]["receive"], true);

    // Received, draft, waiting and cancelled: nothing to receive.
    receive_po(&s.alpha, &order, &["4"]).await?;
    let draft = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "1")]).await?;
    let waiting = set_po_state(
        &purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "1")]).await?,
        PoState::ToApprove,
    )
    .await?;
    let cancelled = set_po_state(
        &purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "1")]).await?,
        PoState::Cancelled,
    )
    .await?;
    for order in [&order, &draft, &waiting, &cancelled] {
        let props = page_props(&app, &receiver, order).await;
        assert_eq!(props["can"]["receive"], false, "{:?}", props["order"]["state"]);
    }
    // Only an approved PO shows the Received column.
    assert_eq!(page_props(&app, &receiver, &order).await["order"]["received"], true);
    assert_eq!(page_props(&app, &receiver, &draft).await["order"]["received"], false);
    assert_eq!(
        page_props(&app, &receiver, &cancelled).await["order"]["received"],
        false
    );

    // A new PO: nothing to receive.
    app.get("/alpha/purchase-orders/create")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("can.receive", false);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// After a receipt
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn back_to_draft_and_cancel_are_refused_after_a_receipt(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    receive_po(&s.alpha, &order, &["6"]).await?;

    for step in ["draft", "cancellation"] {
        app.post(format!("/alpha/purchase-orders/{}/{step}", order.id))
            .acting_as(&s.alpha_user)
            .json(json!({}))
            .await
            .assert_invalid(&["state"]);
    }
    // Received in full, too.
    receive_po(&s.alpha, &order, &["4"]).await?;
    for step in ["draft", "cancellation"] {
        app.post(format!("/alpha/purchase-orders/{}/{step}", order.id))
            .acting_as(&s.alpha_user)
            .json(json!({}))
            .await
            .assert_invalid(&["state"]);
    }
    assert_eq!(reload(&order).await.state, PoState::Received);
    Ok(())
}
