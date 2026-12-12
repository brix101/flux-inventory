//! Sprint 15 slice 6, edges of receiving from the PO page: `can.receive` and the Received column in
//! every state and for every kind of user, No backorder twice, on a received PO, with deny
//! overrides and as a super admin, the Forecast drop per PO, the backorder prop, and the History
//! text the page shows after a receive and a closure.

use crate::support::{
    TwoCompanies, approved_po, entries, member_in, page_history, po_line, product, purchase_order, put_in_groups,
    receive_po, set_po_state, supplier, two_companies,
};
use app::access::Permission;
use app::audit;
use app::models::{Company, Partner, PermissionOverride, PoState, Product, PurchaseOrder, StockLevel, User};
use app::purchasing;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["purchase_manager"]).await?;
    audit::act_as(&s.alpha_user);
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    Ok(Setup { s, acme, bolt })
}

fn page_url(order: &PurchaseOrder) -> String {
    format!("/alpha/purchase-orders/{}", order.id)
}

fn closure_url(order: &PurchaseOrder) -> String {
    format!("/alpha/purchase-orders/{}/closure", order.id)
}

async fn reload(order: &PurchaseOrder) -> PurchaseOrder {
    PurchaseOrder::find_or_fail(order.id).await.expect("the PO")
}

async fn props(app: &Application, user: &User, order: &PurchaseOrder) -> Value {
    let response = app.get(page_url(order)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    json!({
        "order": page.prop("order").cloned().unwrap_or(Value::Null),
        "can": page.prop("can").cloned().unwrap_or(Value::Null),
    })
}

async fn deny(company: &Company, user: &User, permission: Permission) -> laravel::Result<()> {
    create!(PermissionOverride {
        company_id: company.id,
        user_id: user.id,
        permission: permission.name(),
        granted: false,
    })
    .await?;
    Ok(())
}

async fn closed_entries(order: &PurchaseOrder) -> laravel::Result<usize> {
    Ok(entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await?
        .into_iter()
        .filter(|entry| entry.event == "po.closed")
        .count())
}

// ---------------------------------------------------------------------------------------------
// The Receive button and the Received column in each state
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn can_receive_and_the_received_column_follow_the_state(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let receiver = member_in(&s.alpha, "Rae Receiver", "rae@poedges.test", &["inventory_user"]).await?;
    let line = || vec![po_line(&bolt, "10", "1")];

    let draft = purchase_order(&s.alpha, &acme, &s.alpha_user, line()).await?;
    let waiting = set_po_state(
        &purchase_order(&s.alpha, &acme, &s.alpha_user, line()).await?,
        PoState::ToApprove,
    )
    .await?;
    let approved = approved_po(&s.alpha, &acme, &s.alpha_user, line()).await?;
    let partial = approved_po(&s.alpha, &acme, &s.alpha_user, line()).await?;
    receive_po(&s.alpha, &partial, &["6"]).await?;
    let received = approved_po(&s.alpha, &acme, &s.alpha_user, line()).await?;
    receive_po(&s.alpha, &received, &["10"]).await?;
    let closed = approved_po(&s.alpha, &acme, &s.alpha_user, line()).await?;
    receive_po(&s.alpha, &closed, &["3"]).await?;
    app.post(closure_url(&closed))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    let cancelled = set_po_state(
        &purchase_order(&s.alpha, &acme, &s.alpha_user, line()).await?,
        PoState::Cancelled,
    )
    .await?;

    for (order, can_receive, column, received_quantity) in [
        (&draft, false, false, "0.000"),
        (&waiting, false, false, "0.000"),
        (&approved, true, true, "0.000"),
        (&partial, true, true, "6.000"),
        (&received, false, true, "10.000"),
        (&closed, false, true, "3.000"),
        (&cancelled, false, false, "0.000"),
    ] {
        let props = props(&app, &receiver, order).await;
        let state = props["order"]["state"].clone();
        assert_eq!(props["can"]["receive"], can_receive, "{state}");
        assert_eq!(props["order"]["received"], column, "{state}");
        assert_eq!(
            props["order"]["lines"][0]["receivedQuantity"], received_quantity,
            "{state}"
        );
    }
    let closed_props = props(&app, &receiver, &closed).await;
    assert_eq!(closed_props["order"]["state"], "received");
    assert_eq!(closed_props["order"]["closedBy"], "Mia Member");
    assert!(closed_props["order"]["closedAt"].is_string());
    assert_eq!(closed_props["order"]["backorder"], json!([]));
    // Not closed: no closed by/at.
    let received_props = props(&app, &receiver, &received).await;
    assert_eq!(received_props["order"]["closedBy"], Value::Null);
    assert_eq!(received_props["order"]["closedAt"], Value::Null);
    Ok(())
}

#[laravel::test]
async fn can_receive_for_a_super_admin_and_not_with_a_deny_override(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    let admin = create!(User::factory() { name: "Su Per", email: "super@poedges.test", is_super_admin: true }).await?;
    let denied = member_in(&s.alpha, "No Receive", "noreceive@poedges.test", &["inventory_user"]).await?;
    deny(&s.alpha, &denied, Permission::PurchaseOrdersReceive).await?;

    assert_eq!(props(&app, &admin, &order).await["can"]["receive"], true);
    assert_eq!(props(&app, &denied, &order).await["can"]["receive"], false);
    // The page still shows the Received column to the denied viewer.
    assert_eq!(props(&app, &denied, &order).await["order"]["received"], true);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// No backorder
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn no_backorder_twice_closes_once(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    receive_po(&s.alpha, &order, &["6"]).await?;

    app.post(closure_url(&order))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    let first = reload(&order).await;

    app.post(closure_url(&order))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_invalid(&["state"])
        .assert_json_path(
            "errors.state.0",
            json!(format!("{} is already received.", order.number)),
        );
    let second = reload(&order).await;
    assert_eq!(second.closed_at, first.closed_at);
    assert_eq!(second.closed_by, first.closed_by);
    assert_eq!(closed_entries(&order).await?, 1);
    Ok(())
}

#[laravel::test]
async fn no_backorder_on_a_po_received_in_full_or_over_is_refused(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let mut alpha = s.alpha.clone();
    audit::transaction(async || {
        update!(alpha {
            receipt_tolerance: d("2")
        })
        .await?;
        Ok(())
    })
    .await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    receive_po(&s.alpha, &order, &["10.2"]).await?;
    assert_eq!(reload(&order).await.state, PoState::Received);

    app.post(closure_url(&order))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_invalid(&["state"]);
    let after = reload(&order).await;
    assert_eq!(after.closed_by, None);
    assert_eq!(after.closed_at, None);
    assert_eq!(closed_entries(&order).await?, 0);
    Ok(())
}

#[laravel::test]
async fn no_backorder_with_one_line_over_and_one_short(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let mut alpha = s.alpha.clone();
    audit::transaction(async || {
        update!(alpha {
            receipt_tolerance: d("10")
        })
        .await?;
        Ok(())
    })
    .await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "10", "1"), po_line(&washer, "4", "1")],
    )
    .await?;
    receive_po(&s.alpha, &order, &["11", "1.5"]).await?;

    // Only the short line is a backorder; the over-received one isn't "negative".
    let page = props(&app, &s.alpha_user, &order).await;
    assert_eq!(
        page["order"]["backorder"],
        json!([{ "product": "Washer M8", "quantity": "2.500", "unitName": "pcs" }])
    );

    app.post(closure_url(&order))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    let closed: Vec<_> = entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await?
        .into_iter()
        .filter(|entry| entry.event == "po.closed")
        .collect();
    let not_received = closed[0]
        .changes
        .0
        .iter()
        .find(|change| change.field == "Not received")
        .and_then(|change| change.new.clone());
    assert_eq!(not_received.as_deref(), Some("Washer M8: 2.5 pcs"));
    assert!(purchasing::still_to_receive(s.alpha.id, &washer).await?.is_zero());
    assert!(purchasing::still_to_receive(s.alpha.id, &bolt).await?.is_zero());
    Ok(())
}

#[laravel::test]
async fn no_backorder_as_a_super_admin_and_refused_by_a_deny_override(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let first = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    let second = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    receive_po(&s.alpha, &first, &["6"]).await?;
    receive_po(&s.alpha, &second, &["6"]).await?;

    let denied = member_in(&s.alpha, "No Edit", "noedit@poedges.test", &["purchase_manager"]).await?;
    deny(&s.alpha, &denied, Permission::PurchaseOrdersEdit).await?;
    app.post(closure_url(&first))
        .acting_as(&denied)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert_eq!(reload(&first).await.state, PoState::PartiallyReceived);
    assert_eq!(closed_entries(&first).await?, 0);

    let admin = create!(User::factory() { name: "Su Per", email: "super@poedges2.test", is_super_admin: true }).await?;
    app.post(closure_url(&first))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect();
    let closed = reload(&first).await;
    assert_eq!(closed.state, PoState::Received);
    assert_eq!(closed.closed_by, Some(admin.id));
    assert_eq!(props(&app, &admin, &first).await["order"]["closedBy"], "Su Per");

    // Closing one PO leaves the other's backorder in Forecast.
    assert_eq!(purchasing::still_to_receive(s.alpha.id, &bolt).await?, Decimal::from(4));
    assert_eq!(reload(&second).await.state, PoState::PartiallyReceived);
    Ok(())
}

#[laravel::test]
async fn no_backorder_moves_no_stock(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    receive_po(&s.alpha, &order, &["6"]).await?;
    let levels_before: Vec<Decimal> = StockLevel::query()
        .filter(StockLevel::company_id.eq(s.alpha.id))
        .get()
        .await?
        .into_iter()
        .map(|level| level.quantity)
        .collect();

    app.post(closure_url(&order))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    let levels_after: Vec<Decimal> = StockLevel::query()
        .filter(StockLevel::company_id.eq(s.alpha.id))
        .get()
        .await?
        .into_iter()
        .map(|level| level.quantity)
        .collect();
    assert_eq!(levels_before, levels_after);
    assert_eq!(levels_after, vec![Decimal::from(6)]);
    Ok(())
}

#[laravel::test]
async fn a_refused_no_backorder_comes_back_as_an_error_on_the_page(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    app.post(closure_url(&order))
        .acting_as(&s.alpha_user)
        .from(&page_url(&order))
        .json(json!({}))
        .await
        .assert_invalid(&["state"]);
    app.post(closure_url(&order))
        .acting_as(&s.alpha_user)
        .from(&page_url(&order))
        .form([("x", "1")])
        .await
        .assert_redirect_back_with_errors(&["state"]);
    assert_eq!(reload(&order).await.state, PoState::Approved);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History on the PO page
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_po_history_reads_the_receive_and_the_closure(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    let receiver = member_in(&s.alpha, "Rae Receiver", "rae2@poedges.test", &["inventory_user"]).await?;
    let before = page_history(&app, &s.alpha_user, page_url(&order)).await.len();

    let receipt = receive_po(&s.alpha, &order, &["6"]).await?;
    app.post(closure_url(&order))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();

    // The receiver (Inventory: User) reads the same history.
    let history = page_history(&app, &receiver, page_url(&order)).await;
    assert_eq!(history.len(), before + 2, "{history:#?}");
    let text = serde_json::to_string(&history)?;
    for expected in [
        "po.received",
        "po.closed",
        receipt.number.as_str(),
        "WH/Stock",
        "Hex bolt M8: 6 pcs",
        "Hex bolt M8: 4 pcs",
        "Partially received",
    ] {
        assert!(text.contains(expected), "{expected} missing in {text}");
    }
    Ok(())
}
