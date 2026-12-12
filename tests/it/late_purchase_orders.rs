//! Sprint 15 slice 8, late purchase orders: the Late filter and row flag on the list and its
//! export, the PO page's "Late by N days", and the hourly task that tells the creator once per
//! expected date, after 07:00 company time, only while they can view the PO.

use crate::support::{
    TwoCompanies, entries, group, join, member_in, notifications_of, po_line, product, purchase_order, put_in_groups,
    set_po_state, supplier, two_companies,
};
use app::export::Cell;
use app::http::handlers::purchase_order_exports;
use app::late_purchase_orders::notify_late_purchase_orders;
use app::models::{Company, NotificationKind, Partner, PoState, Product, PurchaseOrder, User};
use app::purchase_order_list::{self, PurchaseOrderListQuery};
use app::records::RecordType;
use app::{audit, notifications};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

/// Alpha (Manila) buys from Acme Supply; both members manage purchasing in their own company.
struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["purchase_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["purchase_manager"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    Ok(Setup { s, acme, bolt })
}

fn at(time: &str) -> Timestamp {
    time.parse().expect("a time")
}

fn date(text: &str) -> Date {
    text.parse().expect("a date")
}

/// A PO in `company` by `creator`, moved to `state`, expected on `expected`.
async fn po(
    t: &Setup,
    company: &Company,
    creator: &User,
    state: PoState,
    expected: Option<&str>,
) -> laravel::Result<PurchaseOrder> {
    let order = purchase_order(company, &t.acme, creator, vec![po_line(&t.bolt, "1", "10.00")]).await?;
    let order = set_po_state(&order, state).await?;
    set_expected(&order, expected).await
}

async fn set_expected(order: &PurchaseOrder, expected: Option<&str>) -> laravel::Result<PurchaseOrder> {
    let mut order = order.clone();
    let expected = expected.map(date);
    audit::transaction(async || {
        update!(order {
            expected_date: expected
        })
        .await?;
        Ok(())
    })
    .await?;
    Ok(order)
}

async fn reload(order: &PurchaseOrder) -> laravel::Result<PurchaseOrder> {
    PurchaseOrder::find_or_fail(order.id).await
}

async fn list(app: &Application, user: &User, url: &str) -> Vec<Value> {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("purchaseOrders.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("a list of rows")
}

fn numbers(rows: &[Value]) -> Vec<String> {
    let mut numbers: Vec<String> = rows
        .iter()
        .map(|row| row["number"].as_str().expect("a number").to_owned())
        .collect();
    numbers.sort();
    numbers
}

fn sorted(orders: &[&PurchaseOrder]) -> Vec<String> {
    let mut numbers: Vec<String> = orders.iter().map(|order| order.number.clone()).collect();
    numbers.sort();
    numbers
}

fn query(value: Value) -> PurchaseOrderListQuery {
    serde_json::from_value(value).expect("list query")
}

async fn exported(company: &Company, value: Value) -> laravel::Result<Vec<String>> {
    let sheet = purchase_order_exports::sheet(company, &query(value), None).await?;
    let mut numbers: Vec<String> = sheet
        .rows
        .iter()
        .map(|row| match &row[0] {
            Cell::Text(number) => number.clone(),
            other => panic!("a number cell, got {other:?}"),
        })
        .collect();
    numbers.sort();
    Ok(numbers)
}

async fn late_days(app: &Application, user: &User, order: &PurchaseOrder) -> Value {
    let response = app
        .get(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(user)
        .await;
    let page = response.assert_ok().assert_inertia();
    page.prop("order").expect("an order")["lateDays"].clone()
}

// ---------------------------------------------------------------------------------------------
// Which POs are late, the list, its export and the page
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn only_approved_and_partially_received_pos_past_their_date_are_listed_late(
    app: Application,
) -> laravel::Result<()> {
    // 02:00 UTC on the 12th: 10:00 on the 12th in Manila.
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let (alpha, mia) = (&t.s.alpha, &t.s.alpha_user);
    let approved = po(&t, alpha, mia, PoState::Approved, Some("2026-12-10")).await?;
    let partial = po(&t, alpha, mia, PoState::PartiallyReceived, Some("2026-12-11")).await?;
    let mut not_late = Vec::new();
    for state in [
        PoState::Draft,
        PoState::ToApprove,
        PoState::Received,
        PoState::Cancelled,
    ] {
        not_late.push(po(&t, alpha, mia, state, Some("2026-12-01")).await?);
    }
    not_late.push(po(&t, alpha, mia, PoState::Approved, Some("2026-12-12")).await?);
    not_late.push(po(&t, alpha, mia, PoState::Approved, None).await?);
    // Beta's late PO never shows in Alpha.
    let beta_supplier = supplier(&t.s.beta, "Beta Only Supply").await?;
    let beta_order = purchase_order(
        &t.s.beta,
        &beta_supplier,
        &t.s.beta_user,
        vec![po_line(&t.bolt, "1", "1.00")],
    )
    .await?;
    let beta_order = set_po_state(&beta_order, PoState::Approved).await?;
    set_expected(&beta_order, Some("2026-12-01")).await?;

    let late = sorted(&[&approved, &partial]);
    assert_eq!(numbers(&list(&app, mia, "/alpha/purchase-orders?late=1").await), late);

    // Every row says whether it is late.
    let rows = list(&app, mia, "/alpha/purchase-orders?per_page=25").await;
    assert_eq!(rows.len(), 8);
    for row in &rows {
        let number = row["number"].as_str().expect("a number");
        assert_eq!(row["late"], json!(late.contains(&number.to_owned())), "{number}");
    }

    // With the other filters, Group by and the export.
    assert_eq!(
        numbers(&list(&app, mia, "/alpha/purchase-orders?late=1&state=partially_received").await),
        vec![partial.number.clone()]
    );
    assert!(
        list(&app, mia, "/alpha/purchase-orders?late=1&state=draft")
            .await
            .is_empty()
    );
    assert_eq!(
        numbers(
            &list(
                &app,
                mia,
                &format!("/alpha/purchase-orders?late=1&supplier={}", t.acme.id)
            )
            .await
        ),
        late
    );
    let response = app
        .get("/alpha/purchase-orders?late=1&group_by=state")
        .acting_as(mia)
        .await;
    let page = response.assert_ok().assert_inertia();
    let groups: Vec<(String, i64)> = page
        .prop("groups")
        .and_then(Value::as_array)
        .expect("groups")
        .iter()
        .map(|group| {
            (
                group["key"].as_str().expect("a key").to_owned(),
                group["count"].as_i64().expect("a count"),
            )
        })
        .collect();
    assert_eq!(
        groups,
        vec![("approved".to_owned(), 1), ("partially_received".to_owned(), 1)]
    );
    assert_eq!(page.prop("filters.late"), Some(&json!("1")));

    assert_eq!(exported(alpha, json!({ "late": "1" })).await?, late);
    assert_eq!(
        exported(alpha, json!({ "late": "1", "group_by": "supplier" })).await?,
        late
    );
    assert_eq!(
        exported(&t.s.beta, json!({ "late": "1" })).await?,
        vec![beta_order.number.clone()]
    );
    assert_eq!(
        purchase_order_list::describe(alpha, &query(json!({ "late": "1", "state": "approved" }))).await?,
        "State Approved; Late"
    );
    Ok(())
}

#[laravel::test]
async fn the_late_filter_needs_purchase_order_view(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let seller = member_in(&t.s.alpha, "Sam Seller", "sam@seller.test", &["sales_manager"]).await?;
    app.get("/alpha/purchase-orders?late=1")
        .acting_as(&seller)
        .await
        .assert_forbidden();
    // A Beta member can't list Alpha's late POs.
    app.get("/alpha/purchase-orders?late=1")
        .acting_as(&t.s.beta_user)
        .await
        .assert_forbidden();
    Ok(())
}

#[laravel::test]
async fn yesterday_in_manila_is_late_just_after_manila_midnight(app: Application) -> laravel::Result<()> {
    // 16:30 UTC on the 11th is 00:30 on the 12th in Manila: the 11th is past there, today in UTC.
    app.travel_to(at("2026-12-11T16:30:00Z"));
    let t = setup().await?;
    let order = po(&t, &t.s.alpha, &t.s.alpha_user, PoState::Approved, Some("2026-12-11")).await?;

    assert_eq!(
        numbers(&list(&app, &t.s.alpha_user, "/alpha/purchase-orders?late=1").await),
        vec![order.number.clone()]
    );
    assert_eq!(late_days(&app, &t.s.alpha_user, &order).await, json!(1));

    // Just before Manila midnight: still due today.
    app.travel_to(at("2026-12-11T15:59:00Z"));
    assert!(
        list(&app, &t.s.alpha_user, "/alpha/purchase-orders?late=1")
            .await
            .is_empty()
    );
    assert_eq!(late_days(&app, &t.s.alpha_user, &order).await, Value::Null);
    Ok(())
}

#[laravel::test]
async fn the_badge_goes_when_the_date_moves_forward_or_everything_is_received(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let order = po(&t, &t.s.alpha, mia, PoState::PartiallyReceived, Some("2026-12-09")).await?;
    assert_eq!(late_days(&app, mia, &order).await, json!(3));

    let moved = set_expected(&order, Some("2026-12-20")).await?;
    assert_eq!(late_days(&app, mia, &moved).await, Value::Null);

    let moved = set_expected(&moved, Some("2026-12-09")).await?;
    assert_eq!(late_days(&app, mia, &moved).await, json!(3));
    set_po_state(&moved, PoState::Received).await?;
    assert_eq!(late_days(&app, mia, &moved).await, Value::Null);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The hourly task
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_creator_is_told_once_after_seven_in_the_company_timezone(app: Application) -> laravel::Result<()> {
    // 22:30 UTC on the 11th: 06:30 on the 12th in Manila, a day after the expected date.
    app.travel_to(at("2026-12-11T22:30:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let order = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-10")).await?;
    let history = entries(PurchaseOrder::RECORD_TYPE, order.id).await?.len();

    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert!(notifications_of(mia).await?.is_empty());
    assert_eq!(reload(&order).await?.late_notified_for, None);

    // 07:00 in Manila.
    app.travel_to(at("2026-12-11T23:00:00Z"));
    assert_eq!(notify_late_purchase_orders().await?, 1);
    let sent = notifications_of(mia).await?;
    assert_eq!(sent.len(), 1);
    let notification = &sent[0];
    assert_eq!(notification.kind, NotificationKind::Late);
    assert_eq!(notification.company_id, t.s.alpha.id);
    assert_eq!(notification.actor_id, None);
    assert_eq!(notification.actor_name, notifications::SYSTEM);
    assert_eq!(notification.record_type, RecordType::PurchaseOrder);
    assert_eq!(notification.record_id, order.id);
    assert_eq!(notification.data.0.number.as_deref(), Some(order.number.as_str()));
    assert_eq!(notification.data.0.supplier.as_deref(), Some("Acme Supply"));
    assert_eq!(notification.data.0.expected_date, Some(date("2026-12-10")));

    let stored = reload(&order).await?;
    assert_eq!(stored.late_notified_for, Some(date("2026-12-10")));
    // No History entry.
    assert_eq!(entries(PurchaseOrder::RECORD_TYPE, order.id).await?.len(), history);

    // A second run, that hour or the next day, sends nothing.
    assert_eq!(notify_late_purchase_orders().await?, 0);
    app.travel_to(at("2026-12-13T01:00:00Z"));
    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert_eq!(notifications_of(mia).await?.len(), 1);

    // A moved date that passes again notifies once more.
    let moved = set_expected(&stored, Some("2026-12-14")).await?;
    assert_eq!(notify_late_purchase_orders().await?, 0);
    app.travel_to(at("2026-12-15T00:00:00Z"));
    assert_eq!(notify_late_purchase_orders().await?, 1);
    assert_eq!(notify_late_purchase_orders().await?, 0);
    let sent = notifications_of(mia).await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].data.0.expected_date, Some(date("2026-12-14")));
    assert_eq!(reload(&moved).await?.late_notified_for, Some(date("2026-12-14")));
    Ok(())
}

#[laravel::test]
async fn drafts_waiting_received_and_cancelled_pos_are_never_notified(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let mut orders = Vec::new();
    for state in [
        PoState::Draft,
        PoState::ToApprove,
        PoState::Received,
        PoState::Cancelled,
    ] {
        orders.push(po(&t, &t.s.alpha, mia, state, Some("2026-12-01")).await?);
    }
    orders.push(po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-12")).await?);
    orders.push(po(&t, &t.s.alpha, mia, PoState::Approved, None).await?);

    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert!(notifications_of(mia).await?.is_empty());
    for order in &orders {
        assert_eq!(reload(order).await?.late_notified_for, None, "{:?}", order.state);
    }
    Ok(())
}

#[laravel::test]
async fn a_partially_received_po_is_notified_too(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    po(
        &t,
        &t.s.alpha,
        &t.s.alpha_user,
        PoState::PartiallyReceived,
        Some("2026-12-11"),
    )
    .await?;
    assert_eq!(notify_late_purchase_orders().await?, 1);
    assert_eq!(notifications_of(&t.s.alpha_user).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_creator_who_cannot_view_the_po_is_not_told_but_the_date_is_kept(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let buyer = member_in(&t.s.alpha, "Bob Buyer", "bob@buyer.test", &["purchase_user"]).await?;
    let order = po(&t, &t.s.alpha, &buyer, PoState::Approved, Some("2026-12-10")).await?;
    // Bob moves to sales: no `purchase-orders:view` any more.
    group(&t.s.alpha, "purchase_user").await?.users().detach(&buyer).await?;
    put_in_groups(&t.s.alpha, &buyer, &["sales_manager"]).await?;

    // A creator who left the company is skipped the same way.
    let leaver = member_in(&t.s.alpha, "Lea Leaver", "lea@leaver.test", &["purchase_user"]).await?;
    let left = po(&t, &t.s.alpha, &leaver, PoState::Approved, Some("2026-12-10")).await?;
    t.s.alpha.users().detach(&leaver).await?;

    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert!(notifications_of(&buyer).await?.is_empty());
    assert!(notifications_of(&leaver).await?.is_empty());
    assert_eq!(reload(&order).await?.late_notified_for, Some(date("2026-12-10")));
    assert_eq!(reload(&left).await?.late_notified_for, Some(date("2026-12-10")));

    // Given view back the same day, nothing more comes for that date.
    put_in_groups(&t.s.alpha, &buyer, &["purchase_user"]).await?;
    assert_eq!(notify_late_purchase_orders().await?, 0);
    Ok(())
}

#[laravel::test]
async fn each_company_waits_for_seven_in_its_own_timezone(app: Application) -> laravel::Result<()> {
    // 00:30 UTC on the 12th: 08:30 in Manila, still before 07:00 in UTC.
    app.travel_to(at("2026-12-12T00:30:00Z"));
    let t = setup().await?;
    let mut beta = t.s.beta.clone();
    audit::transaction(async || {
        update!(beta { timezone: "UTC" }).await?;
        Ok(())
    })
    .await?;
    // Mia buys in both companies.
    let mia = &t.s.alpha_user;
    join(&beta, mia).await?;
    put_in_groups(&beta, mia, &["purchase_manager"]).await?;
    let alpha_order = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-10")).await?;
    let beta_order = po(&t, &beta, mia, PoState::Approved, Some("2026-12-10")).await?;

    assert_eq!(notify_late_purchase_orders().await?, 1);
    let sent = notifications_of(mia).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].company_id, sent[0].record_id), (t.s.alpha.id, alpha_order.id));
    assert_eq!(reload(&beta_order).await?.late_notified_for, None);

    // 07:00 UTC: Beta's goes, in Beta.
    app.travel_to(at("2026-12-12T07:00:00Z"));
    assert_eq!(notify_late_purchase_orders().await?, 1);
    let sent = notifications_of(mia).await?;
    assert_eq!(sent.len(), 2);
    assert_eq!((sent[1].company_id, sent[1].record_id), (beta.id, beta_order.id));
    Ok(())
}

#[laravel::test]
async fn an_inactive_company_is_skipped(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let order = po(&t, &t.s.alpha, &t.s.alpha_user, PoState::Approved, Some("2026-12-10")).await?;
    let mut alpha = t.s.alpha.clone();
    audit::transaction(async || {
        update!(alpha { is_active: false }).await?;
        Ok(())
    })
    .await?;
    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert_eq!(reload(&order).await?.late_notified_for, None);
    Ok(())
}

#[laravel::test]
async fn the_line_is_redacted_for_a_reader_who_lost_view(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let buyer = member_in(&t.s.alpha, "Bob Buyer", "bob@buyer.test", &["purchase_user"]).await?;
    let order = po(&t, &t.s.alpha, &buyer, PoState::Approved, Some("2026-12-10")).await?;
    notify_late_purchase_orders().await?;

    let shown = notifications::lines(&buyer, notifications_of(&buyer).await?).await?;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].label.as_deref(), Some(order.number.as_str()));
    let data = serde_json::to_value(&shown[0].data)?;
    assert_eq!(
        data,
        json!({ "number": order.number, "supplier": "Acme Supply", "expectedDate": "2026-12-10" })
    );

    // Bob loses `purchase-orders:view`; read in a new request, the line names nothing.
    group(&t.s.alpha, "purchase_user").await?.users().detach(&buyer).await?;
    let response = app.get("/alpha/notifications/latest").acting_as(&buyer).await;
    let body = response.assert_ok().json();
    let text = body.to_string();
    assert!(!text.contains(&order.number), "{text}");
    assert!(!text.contains("Acme Supply"), "{text}");
    assert!(!text.contains("2026-12-10"), "{text}");
    assert!(text.contains("\"kind\":\"late\""), "{text}");
    Ok(())
}

#[laravel::test]
async fn the_command_runs_the_task_now(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    po(&t, &t.s.alpha, &t.s.alpha_user, PoState::Approved, Some("2026-12-10")).await?;
    app.command("purchase-orders:notify-late")
        .await
        .assert_successful()
        .assert_error_output_contains("Notified 1 late purchase order(s).");
    assert_eq!(notifications_of(&t.s.alpha_user).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_company_with_an_invalid_timezone_uses_utc(app: Application) -> laravel::Result<()> {
    // 23:00 UTC on the 11th: 07:00 on the 12th in Manila, still the 11th in UTC.
    app.travel_to(at("2026-12-11T23:00:00Z"));
    let t = setup().await?;
    let mut alpha = t.s.alpha.clone();
    audit::transaction(async || {
        update!(alpha { timezone: "Not/A_Zone" }).await?;
        Ok(())
    })
    .await?;
    let mia = &t.s.alpha_user;
    let older = po(&t, &alpha, mia, PoState::Approved, Some("2026-12-10")).await?;
    let due_today = po(&t, &alpha, mia, PoState::Approved, Some("2026-12-11")).await?;

    // Today is the 11th (UTC), not the 12th (Manila).
    assert_eq!(
        numbers(&list(&app, mia, "/alpha/purchase-orders?late=1").await),
        vec![older.number.clone()]
    );
    assert_eq!(late_days(&app, mia, &older).await, json!(1));
    assert_eq!(late_days(&app, mia, &due_today).await, Value::Null);

    // 06:30 UTC on the 12th (14:30 in Manila): before 07:00 in UTC, nothing goes.
    app.travel_to(at("2026-12-12T06:30:00Z"));
    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert_eq!(reload(&older).await?.late_notified_for, None);

    // 07:00 UTC: both are late on the 12th.
    app.travel_to(at("2026-12-12T07:00:00Z"));
    assert_eq!(notify_late_purchase_orders().await?, 2);
    assert_eq!(notifications_of(mia).await?.len(), 2);
    Ok(())
}

#[laravel::test]
async fn a_super_admin_creator_is_told_only_while_a_member(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let root = create!(User::factory().super_admin() { name: "Root Admin", email: "root@late.test" }).await?;
    join(&t.s.alpha, &root).await?;
    let order = po(&t, &t.s.alpha, &root, PoState::Approved, Some("2026-12-10")).await?;

    // A member with no groups: a super admin may view anyway.
    assert_eq!(notify_late_purchase_orders().await?, 1);
    assert_eq!(notifications_of(&root).await?.len(), 1);

    // No longer a member: the next late date tells nobody, and is still recorded.
    t.s.alpha.users().detach(&root).await?;
    let moved = set_expected(&reload(&order).await?, Some("2026-12-11")).await?;
    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert_eq!(notifications_of(&root).await?.len(), 1);
    assert_eq!(reload(&moved).await?.late_notified_for, Some(date("2026-12-11")));
    Ok(())
}

#[laravel::test]
async fn the_arrows_follow_the_late_filter(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let first = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-10")).await?;
    let on_time = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-20")).await?;
    let second = po(&t, &t.s.alpha, mia, PoState::PartiallyReceived, Some("2026-12-11")).await?;

    let rows = list(&app, mia, "/alpha/purchase-orders?late=1&sort=number").await;
    let ids: Vec<i64> = rows.iter().map(|row| row["id"].as_i64().expect("an id")).collect();
    assert_eq!(ids, vec![first.id, second.id]);
    for (index, id) in ids.iter().enumerate() {
        let found = neighbours(&app, mia, &format!("/alpha/purchase-orders/{id}?late=1&sort=number")).await;
        assert_eq!(
            found,
            json!({
                "position": index + 1,
                "total": 2,
                "previousId": index.checked_sub(1).map(|before| ids[before]),
                "nextId": ids.get(index + 1),
                "page": 1,
            }),
            "row {index}"
        );
    }
    // The PO on time has no arrows under the Late filter.
    let url = format!("/alpha/purchase-orders/{}?late=1", on_time.id);
    assert_eq!(neighbours(&app, mia, &url).await, Value::Null);
    Ok(())
}

async fn neighbours(app: &Application, user: &User, url: &str) -> Value {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    let page = page.load_deferred_props().await;
    page.prop("neighbours").cloned().expect("a neighbours prop")
}
