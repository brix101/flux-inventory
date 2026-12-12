//! Sprint 15 slice 8, late purchase orders, edge cases beside `late_purchase_orders.rs`: real
//! receipts, the 07:00 boundary in other timezones, filter values, isolation of Group by and the
//! export, a date moved on the page, the line as the bell reads it, and repeated or concurrent runs.

use crate::support::{
    TwoCompanies, approved_po, entries, join, notifications_of, po_line, product, purchase_order, put_in_groups,
    receive_po, set_po_state, supplier, two_companies,
};
use app::audit;
use app::export::Cell;
use app::http::handlers::purchase_order_exports;
use app::late_purchase_orders::notify_late_purchase_orders;
use app::models::{AuditLog, Company, Partner, PoState, Product, PurchaseOrder, User};
use app::purchase_order_list::PurchaseOrderListQuery;
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
    nut: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["purchase_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["purchase_manager"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    Ok(Setup { s, acme, bolt, nut })
}

fn at(time: &str) -> Timestamp {
    time.parse().expect("a time")
}

fn date(text: &str) -> Date {
    text.parse().expect("a date")
}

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

async fn set_timezone(company: &Company, zone: &str) -> laravel::Result<Company> {
    let mut company = company.clone();
    audit::transaction(async || {
        update!(company { timezone: zone }).await?;
        Ok(())
    })
    .await?;
    Ok(company)
}

async fn reload(order: &PurchaseOrder) -> laravel::Result<PurchaseOrder> {
    PurchaseOrder::find_or_fail(order.id).await
}

async fn page(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    json!({
        "rows": page.prop("purchaseOrders.data").cloned().unwrap_or(Value::Null),
        "groups": page.prop("groups").cloned().unwrap_or(Value::Null),
        "filters": page.prop("filters").cloned().unwrap_or(Value::Null),
    })
}

fn numbers(rows: &Value) -> Vec<String> {
    let mut numbers: Vec<String> = rows
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["number"].as_str().expect("a number").to_owned())
        .collect();
    numbers.sort();
    numbers
}

async fn late_numbers(app: &Application, user: &User, code: &str) -> Vec<String> {
    numbers(&page(app, user, &format!("/{code}/purchase-orders?late=1")).await["rows"])
}

async fn late_days(app: &Application, user: &User, code: &str, order: &PurchaseOrder) -> Value {
    let response = app
        .get(format!("/{code}/purchase-orders/{}", order.id))
        .acting_as(user)
        .await;
    let page = response.assert_ok().assert_inertia();
    page.prop("order").expect("an order")["lateDays"].clone()
}

async fn exported(company: &Company, value: Value) -> laravel::Result<Vec<String>> {
    let query: PurchaseOrderListQuery = serde_json::from_value(value).expect("list query");
    let sheet = purchase_order_exports::sheet(company, &query, None).await?;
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

async fn audit_count() -> laravel::Result<usize> {
    Ok(AuditLog::query().get().await?.len())
}

// ---------------------------------------------------------------------------------------------
// Lateness through real receipts
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_po_received_in_part_is_late_and_goes_off_once_everything_is_received(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let order = approved_po(
        &t.s.alpha,
        &t.acme,
        mia,
        vec![po_line(&t.bolt, "10", "1.00"), po_line(&t.nut, "5", "1.00")],
    )
    .await?;
    let order = set_expected(&order, Some("2026-12-09")).await?;
    receive_po(&t.s.alpha, &order, &["4", ""]).await?;
    assert_eq!(reload(&order).await?.state, PoState::PartiallyReceived);

    assert_eq!(late_numbers(&app, mia, "alpha").await, vec![order.number.clone()]);
    assert_eq!(late_days(&app, mia, "alpha", &order).await, json!(3));
    assert_eq!(notify_late_purchase_orders().await?, 1);

    receive_po(&t.s.alpha, &order, &["6", "5"]).await?;
    assert_eq!(reload(&order).await?.state, PoState::Received);
    assert!(late_numbers(&app, mia, "alpha").await.is_empty());
    assert_eq!(late_days(&app, mia, "alpha", &order).await, Value::Null);
    let rows = page(&app, mia, "/alpha/purchase-orders").await;
    assert_eq!(rows["rows"][0]["late"], json!(false));
    Ok(())
}

#[laravel::test]
async fn a_po_received_in_full_before_the_run_is_never_notified(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let order = approved_po(&t.s.alpha, &t.acme, mia, vec![po_line(&t.bolt, "3", "1.00")]).await?;
    let order = set_expected(&order, Some("2026-12-01")).await?;
    receive_po(&t.s.alpha, &order, &["3"]).await?;

    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert!(notifications_of(mia).await?.is_empty());
    assert_eq!(reload(&order).await?.late_notified_for, None);
    Ok(())
}

#[laravel::test]
async fn late_days_count_whole_days_across_months_and_years(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let cases = [
        ("2026-12-11", 1),
        ("2026-11-12", 30),
        ("2026-02-28", 287),
        ("2025-12-12", 365),
        ("2024-12-12", 730),
    ];
    for (expected, days) in cases {
        let order = po(&t, &t.s.alpha, mia, PoState::Approved, Some(expected)).await?;
        assert_eq!(late_days(&app, mia, "alpha", &order).await, json!(days), "{expected}");
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// 07:00 in the company's own zone
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn kolkata_gets_it_at_seven_exactly_not_a_minute_before(app: Application) -> laravel::Result<()> {
    // 01:29 UTC is 06:59 in Kolkata (+05:30).
    app.travel_to(at("2026-12-12T01:29:00Z"));
    let t = setup().await?;
    let alpha = set_timezone(&t.s.alpha, "Asia/Kolkata").await?;
    let mia = &t.s.alpha_user;
    po(&t, &alpha, mia, PoState::Approved, Some("2026-12-11")).await?;

    assert_eq!(notify_late_purchase_orders().await?, 0);
    app.travel_to(at("2026-12-12T01:29:59Z"));
    assert_eq!(notify_late_purchase_orders().await?, 0);
    app.travel_to(at("2026-12-12T01:30:00Z"));
    assert_eq!(notify_late_purchase_orders().await?, 1);
    assert_eq!(notifications_of(mia).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn tonga_is_late_and_told_while_utc_is_still_on_the_expected_day(app: Application) -> laravel::Result<()> {
    // 17:59 UTC on the 11th is 06:59 on the 12th in Tonga (+13).
    app.travel_to(at("2026-12-11T17:59:00Z"));
    let t = setup().await?;
    let alpha = set_timezone(&t.s.alpha, "Pacific/Tongatapu").await?;
    let mia = &t.s.alpha_user;
    let order = po(&t, &alpha, mia, PoState::Approved, Some("2026-12-11")).await?;

    assert_eq!(late_numbers(&app, mia, "alpha").await, vec![order.number.clone()]);
    assert_eq!(late_days(&app, mia, "alpha", &order).await, json!(1));
    assert_eq!(notify_late_purchase_orders().await?, 0);

    app.travel_to(at("2026-12-11T18:00:00Z"));
    assert_eq!(notify_late_purchase_orders().await?, 1);
    Ok(())
}

#[laravel::test]
async fn los_angeles_is_not_late_while_utc_is_already_past_the_date(app: Application) -> laravel::Result<()> {
    // 05:00 UTC on the 12th is 21:00 on the 11th in Los Angeles: the 11th is still today there.
    app.travel_to(at("2026-12-12T05:00:00Z"));
    let t = setup().await?;
    let alpha = set_timezone(&t.s.alpha, "America/Los_Angeles").await?;
    let mia = &t.s.alpha_user;
    let order = po(&t, &alpha, mia, PoState::Approved, Some("2026-12-11")).await?;

    assert!(late_numbers(&app, mia, "alpha").await.is_empty());
    assert_eq!(late_days(&app, mia, "alpha", &order).await, Value::Null);
    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert_eq!(reload(&order).await?.late_notified_for, None);

    // 14:59 UTC is 06:59 on the 12th there: late, but too early to tell.
    app.travel_to(at("2026-12-12T14:59:00Z"));
    assert_eq!(late_numbers(&app, mia, "alpha").await, vec![order.number.clone()]);
    assert_eq!(notify_late_purchase_orders().await?, 0);
    app.travel_to(at("2026-12-12T15:00:00Z"));
    assert_eq!(notify_late_purchase_orders().await?, 1);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The filter: values, isolation, Group by and the export
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn late_values_other_than_one_are_ignored(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let late = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-01")).await?;
    let on_time = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-30")).await?;
    let mut all = vec![late.number.clone(), on_time.number.clone()];
    all.sort();

    for value in ["0", "abc", "true", "yes", "", "1%201", "%5B1%5D", "-1", "2"] {
        let shown = page(&app, mia, &format!("/alpha/purchase-orders?late={value}")).await;
        assert_eq!(numbers(&shown["rows"]), all, "late={value}");
        let filter = &shown["filters"]["late"];
        assert!(filter.is_null(), "late={value} kept as {filter}");
    }
    // A repeated parameter doesn't crash the page.
    let response = app.get("/alpha/purchase-orders?late=1&late=1").acting_as(mia).await;
    assert!(response.status().as_u16() < 500, "got {}", response.status());

    // The export over HTTP drops the value too: its history names no Late filter.
    app.get("/alpha/purchase-orders/export?late=0")
        .acting_as(mia)
        .header("accept", "application/json")
        .await
        .assert_ok();
    let exports = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .get()
        .await?;
    assert_eq!(exports.len(), 1);
    let text = format!(
        "{} {}",
        serde_json::to_string(&exports[0].changes.0)?,
        exports[0].record_label
    );
    assert!(!text.contains("Late"), "{text}");
    Ok(())
}

#[laravel::test]
async fn betas_late_pos_from_the_same_supplier_never_count_in_alpha(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let ben = &t.s.beta_user;
    // Acme is a shared contact: Beta buys from it too.
    let alpha_late = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-01")).await?;
    let mut beta_late = Vec::new();
    for _ in 0..3 {
        beta_late.push(po(&t, &t.s.beta, ben, PoState::PartiallyReceived, Some("2026-12-01")).await?);
    }

    let shown = page(&app, mia, "/alpha/purchase-orders?late=1&group_by=supplier").await;
    assert_eq!(numbers(&shown["rows"]), vec![alpha_late.number.clone()]);
    let groups = shown["groups"].as_array().expect("groups");
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(groups[0]["key"], json!(t.acme.id.to_string()));
    assert_eq!(groups[0]["count"], json!(1));

    let shown = page(&app, mia, "/alpha/purchase-orders?late=1&group_by=state").await;
    let groups = shown["groups"].as_array().expect("groups");
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(groups[0]["key"], json!("approved"));
    assert_eq!(groups[0]["count"], json!(1));

    // Beta's PO opened by id from Alpha is not there.
    let response = app
        .get(format!("/alpha/purchase-orders/{}", beta_late[0].id))
        .acting_as(mia)
        .await;
    assert!(
        matches!(response.status().as_u16(), 403 | 404),
        "got {}",
        response.status()
    );

    assert_eq!(
        exported(&t.s.alpha, json!({ "late": "1", "group_by": "supplier" })).await?,
        vec![alpha_late.number.clone()]
    );
    let mut betas: Vec<String> = beta_late.iter().map(|order| order.number.clone()).collect();
    betas.sort();
    assert_eq!(
        exported(&t.s.beta, json!({ "late": "1", "group_by": "state" })).await?,
        betas
    );
    Ok(())
}

#[laravel::test]
async fn the_late_export_over_http_names_the_filter_in_history(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-01")).await?;

    app.get("/alpha/purchase-orders/export?late=1")
        .acting_as(mia)
        .header("accept", "application/json")
        .await
        .assert_ok();
    let exports = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .get()
        .await?;
    assert_eq!(exports.len(), 1);
    let text = format!(
        "{} {}",
        serde_json::to_string(&exports[0].changes.0)?,
        exports[0].record_label
    );
    assert!(text.contains("Late"), "{text}");
    Ok(())
}

#[laravel::test]
async fn late_combined_with_to_approve_or_waiting_for_me_shows_nothing(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-01")).await?;
    po(&t, &t.s.alpha, mia, PoState::ToApprove, Some("2026-12-01")).await?;
    for url in [
        "/alpha/purchase-orders?late=1&to_approve=1",
        "/alpha/purchase-orders?late=1&state=to_approve",
        "/alpha/purchase-orders?late=1&state=received",
    ] {
        assert!(numbers(&page(&app, mia, url).await["rows"]).is_empty(), "{url}");
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// A date moved on the page
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn moving_the_date_on_the_page_clears_the_badge_and_a_new_passed_date_notifies_once_more(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let order = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-10")).await?;
    assert_eq!(notify_late_purchase_orders().await?, 1);

    let url = format!("/alpha/purchase-orders/{}", order.id);
    app.put(&url)
        .acting_as(mia)
        .json(json!({ "expected_date": "2026-12-14" }))
        .await
        .assert_redirect();
    assert_eq!(late_days(&app, mia, "alpha", &order).await, Value::Null);
    assert!(late_numbers(&app, mia, "alpha").await.is_empty());
    assert_eq!(notify_late_purchase_orders().await?, 0);

    // The 15th, 07:00 Manila: the new date has passed.
    app.travel_to(at("2026-12-14T23:00:00Z"));
    assert_eq!(late_days(&app, mia, "alpha", &order).await, json!(1));
    assert_eq!(notify_late_purchase_orders().await?, 1);
    assert_eq!(notify_late_purchase_orders().await?, 0);
    let sent = notifications_of(mia).await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].data.0.expected_date, Some(date("2026-12-14")));

    // Clearing the date: never late, never notified.
    app.put(&url)
        .acting_as(mia)
        .json(json!({ "expected_date": null }))
        .await
        .assert_redirect();
    assert_eq!(late_days(&app, mia, "alpha", &order).await, Value::Null);
    assert_eq!(notify_late_purchase_orders().await?, 0);
    Ok(())
}

#[laravel::test]
async fn back_to_draft_and_approved_again_with_the_same_date_is_not_told_twice(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let order = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-10")).await?;
    assert_eq!(notify_late_purchase_orders().await?, 1);

    let order = set_po_state(&reload(&order).await?, PoState::Draft).await?;
    assert_eq!(late_days(&app, mia, "alpha", &order).await, Value::Null);
    assert_eq!(notify_late_purchase_orders().await?, 0);
    set_po_state(&reload(&order).await?, PoState::Approved).await?;
    assert_eq!(late_days(&app, mia, "alpha", &order).await, json!(2));
    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert_eq!(notifications_of(mia).await?.len(), 1);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History and what the run touches
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_run_writes_no_history_at_all_and_changes_nothing_else(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let order = po(&t, &t.s.alpha, mia, PoState::PartiallyReceived, Some("2026-12-10")).await?;
    let before = reload(&order).await?;
    let logged = audit_count().await?;

    assert_eq!(notify_late_purchase_orders().await?, 1);
    assert_eq!(audit_count().await?, logged);
    let after = reload(&order).await?;
    assert_eq!(after.late_notified_for, Some(date("2026-12-10")));
    assert_eq!(after.state, before.state);
    assert_eq!(after.expected_date, before.expected_date);
    assert_eq!(after.total, before.total);
    assert_eq!(after.editor_ids.0, before.editor_ids.0);
    assert_eq!(after.approval_id, before.approval_id);
    assert!(
        entries(PurchaseOrder::RECORD_TYPE, order.id)
            .await?
            .iter()
            .all(|entry| !serde_json::to_string(&entry.changes.0)
                .unwrap_or_default()
                .contains("late_notified_for"))
    );
    Ok(())
}

#[laravel::test]
async fn a_po_without_a_creator_is_marked_and_nobody_is_told(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let mut order = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-10")).await?;
    audit::transaction(async || {
        update!(order { created_by: None }).await?;
        Ok(())
    })
    .await?;

    assert_eq!(notify_late_purchase_orders().await?, 0);
    assert!(notifications_of(mia).await?.is_empty());
    assert_eq!(reload(&order).await?.late_notified_for, Some(date("2026-12-10")));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The line as the bell reads it, and who gets it
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_bell_reads_the_line_in_full_and_only_the_creator_gets_it(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let other = crate::support::member_in(&t.s.alpha, "Pat Purchaser", "pat@buyer.test", &["purchase_manager"]).await?;
    let order = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-10")).await?;
    notify_late_purchase_orders().await?;
    assert!(notifications_of(&other).await?.is_empty());

    let response = app.get("/alpha/notifications/latest").acting_as(mia).await;
    let body = response.assert_ok().json();
    let lines = body.as_array().expect("lines");
    assert_eq!(lines.len(), 1, "{body}");
    let line = &lines[0];
    assert_eq!(line["kind"], json!("late"));
    assert_eq!(line["actorName"], json!("System"));
    assert_eq!(line["recordType"], json!("purchase_order"));
    assert_eq!(line["label"], json!(order.number));
    assert_eq!(line["company"]["code"], json!("alpha"));
    assert_eq!(
        line["data"],
        json!({ "number": order.number, "supplier": "Acme Supply", "expectedDate": "2026-12-10" })
    );
    assert!(line["readAt"].is_null());

    let response = app.get("/alpha/notifications/count").acting_as(mia).await;
    let count = response.assert_ok().json();
    assert!(count.to_string().contains('1'), "{count}");
    Ok(())
}

#[laravel::test]
async fn a_buyer_in_both_companies_gets_one_line_per_company_and_beta_never_reads_alpha(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let ben = &t.s.beta_user;
    join(&t.s.beta, mia).await?;
    put_in_groups(&t.s.beta, mia, &["purchase_manager"]).await?;
    let alpha_order = po(&t, &t.s.alpha, mia, PoState::Approved, Some("2026-12-10")).await?;
    let beta_order = po(&t, &t.s.beta, mia, PoState::Approved, Some("2026-12-10")).await?;
    // Ben's Beta PO goes to Ben only.
    let bens = po(&t, &t.s.beta, ben, PoState::Approved, Some("2026-12-10")).await?;

    assert_eq!(notify_late_purchase_orders().await?, 3);
    let mut mine: Vec<(i64, i64)> = notifications_of(mia)
        .await?
        .iter()
        .map(|line| (line.company_id, line.record_id))
        .collect();
    mine.sort_unstable();
    let mut expected = vec![(t.s.alpha.id, alpha_order.id), (t.s.beta.id, beta_order.id)];
    expected.sort_unstable();
    assert_eq!(mine, expected);
    let bens_lines = notifications_of(ben).await?;
    assert_eq!(bens_lines.len(), 1);
    assert_eq!(
        (bens_lines[0].company_id, bens_lines[0].record_id),
        (t.s.beta.id, bens.id)
    );

    // Ben, not in Alpha, reads nothing of Alpha's PO.
    let response = app.get("/beta/notifications/latest").acting_as(ben).await;
    let text = response.assert_ok().json().to_string();
    assert!(!text.contains("\"code\":\"alpha\""), "{text}");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Repeated and concurrent runs
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_command_twice_sends_once(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    po(&t, &t.s.alpha, &t.s.alpha_user, PoState::Approved, Some("2026-12-10")).await?;
    app.command("purchase-orders:notify-late")
        .await
        .assert_successful()
        .assert_error_output_contains("Notified 1 late purchase order(s).");
    app.command("purchase-orders:notify-late")
        .await
        .assert_successful()
        .assert_error_output_contains("Notified 0 late purchase order(s).");
    assert_eq!(notifications_of(&t.s.alpha_user).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn two_runs_at_once_send_one_line(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-12T02:00:00Z"));
    let t = setup().await?;
    po(&t, &t.s.alpha, &t.s.alpha_user, PoState::Approved, Some("2026-12-10")).await?;
    let first = laravel::task::spawn(notify_late_purchase_orders());
    let second = laravel::task::spawn(notify_late_purchase_orders());
    let total = first.await?? + second.await??;
    assert_eq!(total, 1);
    assert_eq!(notifications_of(&t.s.alpha_user).await?.len(), 1);
    Ok(())
}
