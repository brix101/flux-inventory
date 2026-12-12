//! Sprint 15 slice 1, receiving core, edge cases beside `receiving_core`: every bad row the
//! database must refuse (companies crossed through either side of a key, the tolerance's bounds and
//! the scale Postgres rounds to, closed POs, the notification kinds), the receiving helpers at their
//! rounding boundaries and limits, late days across zones and years, Inventory: User's access with
//! overrides, custom groups and other companies, the tolerance's History, and the receiving routes
//! for guests, other companies and records of another company.

use crate::support::{
    TwoCompanies, approved_po, entries, main_location, member_in, page_history, po_line, po_lines, product,
    set_po_state, supplier, two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::models::{
    AuditLog, Company, Group, GroupPermission, Notification, NotificationData, NotificationKind, Partner,
    PermissionOverride, PoState, Product, PurchaseOrder, PurchaseOrderLine, Receipt, ReceiptLine, User,
};
use app::purchasing::{self, cost_per_stock_unit, days_late, is_late, line_to_stock, receipt_cap};
use app::records::RecordType;
use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

fn date(text: &str) -> Date {
    text.parse().expect("a date")
}

fn at(time: &str) -> Timestamp {
    time.parse().expect("a timestamp")
}

fn check_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_check_violation(&error))
}

fn key_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_foreign_key_violation(&error))
}

fn unique_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_unique_violation(&error))
}

struct World {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
    order: PurchaseOrder,
    line: PurchaseOrderLine,
}

async fn world() -> laravel::Result<World> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "12")]).await?;
    let line = po_lines(&order).await?.remove(0);
    Ok(World {
        s,
        acme,
        bolt,
        order,
        line,
    })
}

async fn raw_receipt(company_id: i64, order_id: i64, location_id: i64, number: &str) -> laravel::Result<Receipt> {
    audit::transaction(async || {
        create!(Receipt {
            company_id: company_id,
            number: number,
            purchase_order_id: order_id,
            location_id: location_id,
            received_at: laravel::now().timestamp(),
        })
        .await
    })
    .await
}

/// A Service-shaped receipt line (no stock quantity, cost or move) with every key given apart.
async fn raw_line(
    company_id: i64,
    receipt_id: i64,
    order_id: i64,
    line: &PurchaseOrderLine,
    quantity: &str,
) -> laravel::Result<ReceiptLine> {
    audit::transaction(async || {
        create!(ReceiptLine {
            company_id: company_id,
            receipt_id: receipt_id,
            purchase_order_id: order_id,
            purchase_order_line_id: line.id,
            product_id: line.product_id,
            quantity: d(quantity),
            unit_id: line.unit_id,
            unit_factor: line.unit_factor.clone(),
            stock_quantity: None,
            unit_cost: None,
            stock_move_id: None,
        })
        .await
    })
    .await
}

async fn set_tolerance(company: &mut Company, tolerance: &str) -> laravel::Result<()> {
    audit::transaction(async || {
        update!(company {
            receipt_tolerance: d(tolerance)
        })
        .await
    })
    .await
}

async fn holds(user: &User, company: &Company, permission: Permission) -> laravel::Result<bool> {
    Ok(access::fresh_grants(company.id, user.id).await?.allows(permission))
}

async fn override_permission(
    company: &Company,
    user: &User,
    permission: Permission,
    granted: bool,
) -> laravel::Result<()> {
    create!(PermissionOverride {
        company_id: company.id,
        user_id: user.id,
        permission: permission.name(),
        granted: granted,
    })
    .await?;
    Ok(())
}

async fn run_migration_grant() -> laravel::Result<()> {
    let mut tx = db::begin().await?;
    access::grant_receiving_to_inventory_users(&mut tx).await?;
    tx.commit().await?;
    Ok(())
}

async fn take_receiving_from_inventory_users() -> laravel::Result<()> {
    db::query!(
        "delete from group_permissions where permission in ('purchase-orders:view', 'purchase-orders:receive') \
         and group_id in (select id from groups where key = 'inventory_user')"
    )
    .statement()
    .await?;
    Ok(())
}

fn changes(log: &AuditLog) -> Vec<(String, Option<String>, Option<String>)> {
    log.changes
        .0
        .iter()
        .map(|c| (c.field.clone(), c.old.clone(), c.new.clone()))
        .collect()
}

fn tolerance_change(old: &str, new: &str) -> Vec<(String, Option<String>, Option<String>)> {
    vec![(
        "Over-receipt tolerance (%)".to_owned(),
        Some(old.to_owned()),
        Some(new.to_owned()),
    )]
}

// ---------------------------------------------------------------------------------------------
// Database checks and keys
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_receipt_of_another_company_cant_take_alphas_po_or_location(_app: Application) -> laravel::Result<()> {
    let World {
        s, acme, bolt, order, ..
    } = world().await?;
    let alpha_stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "1")]).await?;

    // Beta's receipt pointing at Alpha's PO, at Alpha's location, or both.
    assert!(key_violation(
        raw_receipt(s.beta.id, order.id, beta_stock.id, "RCPT2600001").await
    ));
    assert!(key_violation(
        raw_receipt(s.beta.id, beta_order.id, alpha_stock.id, "RCPT2600001").await
    ));
    assert!(key_violation(
        raw_receipt(s.beta.id, order.id, alpha_stock.id, "RCPT2600001").await
    ));
    // A PO or location that doesn't exist.
    assert!(key_violation(
        raw_receipt(s.alpha.id, i64::MAX, alpha_stock.id, "RCPT2600001").await
    ));
    assert!(key_violation(
        raw_receipt(s.alpha.id, order.id, i64::MAX, "RCPT2600001").await
    ));

    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_receipt_line_cant_cross_companies_from_either_side(_app: Application) -> laravel::Result<()> {
    let World {
        s,
        acme,
        bolt,
        order,
        line,
    } = world().await?;
    let alpha_stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    let receipt = raw_receipt(s.alpha.id, order.id, alpha_stock.id, "RCPT2600001").await?;
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "1")]).await?;
    let beta_line = po_lines(&beta_order).await?.remove(0);
    let beta_receipt = raw_receipt(s.beta.id, beta_order.id, beta_stock.id, "RCPT2600001").await?;

    // Beta's company id on Alpha's receipt and line.
    assert!(key_violation(
        raw_line(s.beta.id, receipt.id, order.id, &line, "1").await
    ));
    // Alpha's receipt with Beta's PO line, and Beta's receipt with Alpha's PO line.
    assert!(key_violation(
        raw_line(s.alpha.id, receipt.id, order.id, &beta_line, "1").await
    ));
    assert!(key_violation(
        raw_line(s.alpha.id, receipt.id, beta_order.id, &beta_line, "1").await
    ));
    assert!(key_violation(
        raw_line(s.beta.id, beta_receipt.id, beta_order.id, &line, "1").await
    ));
    assert!(key_violation(
        raw_line(s.alpha.id, beta_receipt.id, order.id, &line, "1").await
    ));
    // Alpha's line on Alpha's receipt, but naming another Alpha PO.
    let other = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "5", "1")]).await?;
    assert!(key_violation(
        raw_line(s.alpha.id, receipt.id, other.id, &line, "1").await
    ));

    // The right one goes in.
    raw_line(s.alpha.id, receipt.id, order.id, &line, "1").await?;
    assert_eq!(ReceiptLine::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn a_po_line_or_receipt_with_receipt_lines_cant_be_deleted(_app: Application) -> laravel::Result<()> {
    let World { s, order, line, .. } = world().await?;
    let stock = main_location(&s.alpha).await?;
    let receipt = raw_receipt(s.alpha.id, order.id, stock.id, "RCPT2600001").await?;
    raw_line(s.alpha.id, receipt.id, order.id, &line, "6").await?;

    // `restrict` keys refuse with SQLSTATE 23001, which `is_foreign_key_violation` (23503) misses.
    let restricted = |result: laravel::Result<()>| {
        result.is_err_and(|error| {
            let text = format!("{error:?}");
            text.contains("RESTRICT") || db::is_foreign_key_violation(&error)
        })
    };
    let doomed_line = line.clone();
    assert!(restricted(
        audit::transaction(async || doomed_line.delete().await).await
    ));
    let doomed_receipt = receipt.clone();
    assert!(restricted(
        audit::transaction(async || doomed_receipt.delete().await).await
    ));
    let doomed_order = order.clone();
    assert!(restricted(
        audit::transaction(async || doomed_order.delete().await).await
    ));
    assert_eq!(ReceiptLine::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn receipt_numbers_are_unique_per_company_and_never_blank(_app: Application) -> laravel::Result<()> {
    let World {
        s, acme, bolt, order, ..
    } = world().await?;
    let alpha_stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    let other = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "5", "1")]).await?;
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "1")]).await?;

    raw_receipt(s.alpha.id, order.id, alpha_stock.id, "RCPT2600001").await?;
    // The same number on another of Alpha's POs is still taken.
    assert!(unique_violation(
        raw_receipt(s.alpha.id, other.id, alpha_stock.id, "RCPT2600001").await
    ));
    // Beta has its own series.
    raw_receipt(s.beta.id, beta_order.id, beta_stock.id, "RCPT2600001").await?;

    for blank in ["", " ", "    "] {
        assert!(
            check_violation(raw_receipt(s.alpha.id, order.id, alpha_stock.id, blank).await),
            "{blank:?}"
        );
    }
    // Longer than the column.
    assert!(
        raw_receipt(s.alpha.id, order.id, alpha_stock.id, &"R".repeat(41))
            .await
            .is_err()
    );

    assert_eq!(s.alpha.receipts().count().await?, 1);
    assert_eq!(s.beta.receipts().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn the_supplier_reference_holds_64_characters(_app: Application) -> laravel::Result<()> {
    let World { s, order, .. } = world().await?;
    let stock = main_location(&s.alpha).await?;
    let make = async |number: &str, reference: String| {
        audit::transaction(async || {
            create!(Receipt {
                company_id: s.alpha.id,
                number: number,
                purchase_order_id: order.id,
                location_id: stock.id,
                supplier_reference: Some(reference.clone()),
                received_at: laravel::now().timestamp(),
            })
            .await
        })
        .await
    };

    let kept = make("RCPT2600001", "D".repeat(Receipt::MAX_REFERENCE)).await?;
    assert_eq!(kept.supplier_reference.map(|r| r.len()), Some(64));
    assert!(
        make("RCPT2600002", "D".repeat(Receipt::MAX_REFERENCE + 1))
            .await
            .is_err()
    );
    Ok(())
}

#[laravel::test]
async fn the_tolerance_bounds_hold_at_the_scale_postgres_keeps(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut alpha = s.alpha.clone();

    for refused in ["-0.01", "100.01", "-100", "101", "999"] {
        let mut company = s.alpha.clone();
        assert!(check_violation(set_tolerance(&mut company, refused).await), "{refused}");
    }
    for accepted in ["0", "0.01", "99.99", "100", "100.00"] {
        set_tolerance(&mut alpha, accepted).await?;
        assert_eq!(
            Company::find_or_fail(s.alpha.id).await?.receipt_tolerance,
            d(accepted),
            "{accepted}"
        );
    }
    // Postgres rounds to 2 decimals before the check: 100.004 is stored as 100.00 and passes,
    // 100.005 becomes 100.01 and is refused. The Settings form (slice 4) refuses extra decimals.
    set_tolerance(&mut alpha, "100.004").await?;
    assert_eq!(
        Company::find_or_fail(s.alpha.id).await?.receipt_tolerance.to_string(),
        "100.00"
    );
    let mut company = Company::find_or_fail(s.alpha.id).await?;
    assert!(check_violation(set_tolerance(&mut company, "100.005").await));
    // 2.555 is stored as 2.56 (half away from zero), never 2.55.
    let mut company = Company::find_or_fail(s.alpha.id).await?;
    set_tolerance(&mut company, "2.555").await?;
    assert_eq!(
        Company::find_or_fail(s.alpha.id).await?.receipt_tolerance.to_string(),
        "2.56"
    );
    Ok(())
}

#[laravel::test]
async fn closed_at_needs_a_received_po_in_every_other_state(_app: Application) -> laravel::Result<()> {
    let World { s, order, .. } = world().await?;
    let now = Some(laravel::now().timestamp());
    let close = async |order: &PurchaseOrder| {
        let mut order = order.clone();
        audit::transaction(async || {
            update!(order {
                closed_by: Some(s.alpha_user.id),
                closed_at: now
            })
            .await
        })
        .await
    };

    for state in [
        PoState::Draft,
        PoState::ToApprove,
        PoState::Approved,
        PoState::PartiallyReceived,
        PoState::Cancelled,
    ] {
        let moved = set_po_state(&PurchaseOrder::find_or_fail(order.id).await?, state).await?;
        assert!(check_violation(close(&moved).await), "{state:?}");
    }

    // Once closed, it can't leave received while it keeps its closed stamp.
    let received = set_po_state(&PurchaseOrder::find_or_fail(order.id).await?, PoState::Received).await?;
    close(&received).await?;
    let closed = PurchaseOrder::find_or_fail(order.id).await?;
    assert!(check_violation(set_po_state(&closed, PoState::PartiallyReceived).await));
    assert!(check_violation(set_po_state(&closed, PoState::Cancelled).await));
    assert_eq!(PurchaseOrder::find_or_fail(order.id).await?.state, PoState::Received);
    Ok(())
}

#[laravel::test]
async fn closed_by_is_emptied_when_the_user_goes(_app: Application) -> laravel::Result<()> {
    let World { s, order, .. } = world().await?;
    let closer = member_in(&s.alpha, "Cal Closer", "cal@receiving.test", &["purchase_manager"]).await?;
    let mut received = set_po_state(&order, PoState::Received).await?;
    let now = Some(laravel::now().timestamp());
    audit::transaction(async || {
        update!(received {
            closed_by: Some(closer.id),
            closed_at: now
        })
        .await
    })
    .await?;

    db::query!("delete from users where id = {closer.id}")
        .statement()
        .await?;

    let stored = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(stored.closed_by, None);
    assert!(stored.closed_at.is_some());
    Ok(())
}

#[laravel::test]
async fn notifications_take_late_and_no_unknown_kind(_app: Application) -> laravel::Result<()> {
    let World { s, order, .. } = world().await?;
    let sent = create!(Notification {
        user_id: s.alpha_user.id,
        company_id: s.alpha.id,
        kind: NotificationKind::Late,
        actor_id: None,
        actor_name: "System",
        record_type: RecordType::PurchaseOrder,
        record_id: order.id,
        data: Json(NotificationData::default()),
        created_at: laravel::now().timestamp(),
    })
    .await?;

    // The kind serializes as "late", the value the check allows.
    assert_eq!(serde_json::to_value(NotificationKind::Late).expect("json"), "late");
    assert!(check_violation(
        db::query!("update notifications set kind = 'overdue' where id = {sent.id}")
            .statement()
            .await
    ));
    // The kinds from before still pass.
    for kind in [
        "mentioned",
        "check_requested",
        "approval_requested",
        "approval_decided",
        "late",
    ] {
        db::query!("update notifications set kind = {kind} where id = {sent.id}")
            .statement()
            .await?;
    }
    // A late notification without a supplier or date reads back with neither.
    let stored = Notification::find_or_fail(sent.id).await?;
    assert_eq!(stored.data.0.supplier, None);
    assert_eq!(stored.data.0.expected_date, None);
    let json = serde_json::to_value(&stored.data.0).expect("json");
    assert!(json.get("supplier").is_none() && json.get("expectedDate").is_none());
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Helpers at their boundaries
// ---------------------------------------------------------------------------------------------

#[test]
fn the_cap_at_0_and_100_percent_and_its_cut() {
    // 0% is exactly what was ordered; 100% doubles it.
    assert_eq!(receipt_cap(&d("10"), &d("0")), d("10"));
    assert_eq!(receipt_cap(&d("0.001"), &d("0")), d("0.001"));
    assert_eq!(receipt_cap(&d("10"), &d("100")), d("20"));
    assert_eq!(receipt_cap(&d("0.001"), &d("100")), d("0.002"));
    // A tiny line's tolerance cuts away: 0.001 × 1.02 = 0.00102 → 0.001.
    assert_eq!(receipt_cap(&d("0.001"), &d("2")), d("0.001"));
    // Cut, never rounded: 1.999 × 1.0005 = 1.9999995 would round to 2.000.
    assert_eq!(receipt_cap(&d("1.999"), &d("0.05")).to_string(), "1.999");
    // 0.01%: 100 × 1.0001 = 100.01.
    assert_eq!(receipt_cap(&d("100"), &d("0.01")), d("100.01"));
    // 2.5% of 99.999 = 102.498975 → 102.498.
    assert_eq!(receipt_cap(&d("99.999"), &d("2.5")).to_string(), "102.498");
    // The plan's 100 kg at 2%: 102 accepted, 102.001 above it.
    let cap = receipt_cap(&d("100"), &d("2"));
    assert!(d("102.000") <= cap && d("102.001") > cap);
}

#[test]
fn the_cap_and_conversions_survive_the_largest_column_values() {
    // The largest ordered quantity at 100%: past NUMERIC(14,3), but only compared, never stored.
    assert_eq!(
        receipt_cap(&d("99999999999.999"), &d("100")).to_string(),
        "199999999999.998"
    );
    assert_eq!(
        receipt_cap(&d("99999999999.999"), &d("99.99")).to_string(),
        "199989999999.998"
    );
    // The largest quantity in a big unit: the engine refuses it (stock quantities below 10^11),
    // the helper still computes it exactly.
    assert!(line_to_stock(&d("99999999999.999"), &d("99999999.999999"), &d("1")) > d("99999999999.999"));
    assert_eq!(
        line_to_stock(&d("99999999999.999"), &d("1000"), &d("1")).to_string(),
        "99999999999999.000"
    );
    // The largest price over the smallest factor.
    assert_eq!(
        cost_per_stock_unit(&d("9999999999.9999"), &d("0.000001"), &d("1")).to_string(),
        "9999999999999900.0000"
    );
}

#[test]
fn conversions_round_half_up_where_half_even_would_go_down() {
    // 0.0125 → 0.013 (half even: 0.012); 0.0005 → 0.001 (half even: 0.000).
    assert_eq!(line_to_stock(&d("1"), &d("0.0125"), &d("1")).to_string(), "0.013");
    assert_eq!(line_to_stock(&d("0.001"), &d("0.5"), &d("1")).to_string(), "0.001");
    assert_eq!(line_to_stock(&d("1"), &d("1"), &d("2000")).to_string(), "0.001");
    // 0.0015 → 0.002 either way; 0.0025 → 0.003 (half even: 0.002).
    assert_eq!(line_to_stock(&d("0.003"), &d("0.5"), &d("1")).to_string(), "0.002");
    assert_eq!(line_to_stock(&d("0.005"), &d("0.5"), &d("1")).to_string(), "0.003");
    // Just under half goes down: 0.0004999.. → 0.000.
    assert_eq!(line_to_stock(&d("0.001"), &d("0.4999"), &d("1")).to_string(), "0.000");

    // 0.00005 → 0.0001 (half even: 0.0000); 0.00025 → 0.0003 (half even: 0.0002).
    assert_eq!(
        cost_per_stock_unit(&d("0.0001"), &d("2"), &d("1")).to_string(),
        "0.0001"
    );
    assert_eq!(
        cost_per_stock_unit(&d("0.0005"), &d("2"), &d("1")).to_string(),
        "0.0003"
    );
    // 2.50005 → 2.5001.
    assert_eq!(
        cost_per_stock_unit(&d("250.005"), &d("100"), &d("1")).to_string(),
        "2.5001"
    );
}

#[test]
fn repeating_conversions_round_on_their_true_value() {
    // 1 ÷ 3 and 2 ÷ 3 of a stock unit.
    assert_eq!(line_to_stock(&d("1"), &d("1"), &d("3")).to_string(), "0.333");
    assert_eq!(line_to_stock(&d("2"), &d("1"), &d("3")).to_string(), "0.667");
    // Into a unit 0.000003 big: 333,333.333..
    assert_eq!(
        line_to_stock(&d("1"), &d("1"), &d("0.000003")).to_string(),
        "333333.333"
    );
    // A third of a dozen's price, three times, is not the whole.
    assert_eq!(cost_per_stock_unit(&d("1"), &d("3"), &d("1")).to_string(), "0.3333");
    assert_eq!(cost_per_stock_unit(&d("2"), &d("3"), &d("1")).to_string(), "0.6667");
    // 7 × 12 ÷ 12 comes back whole.
    assert_eq!(line_to_stock(&d("7"), &d("12"), &d("12")).to_string(), "7.000");
}

#[test]
fn tiny_quantities_can_round_to_nothing_in_the_stock_unit() {
    // 0.001 g into kg is 0.000001 kg: 0, which the engine refuses on the line.
    assert!(line_to_stock(&d("0.001"), &d("0.001"), &d("1")).is_zero());
    assert!(line_to_stock(&d("0.001"), &d("0.000001"), &d("1000")).is_zero());
    // 0.001 pcs into a Dozen is 0.0000833..: 0.
    assert!(line_to_stock(&d("0.001"), &d("1"), &d("12")).is_zero());
    // A tiny price becomes a cost of 0, which is allowed.
    assert!(cost_per_stock_unit(&d("0.0001"), &d("1000"), &d("1")).is_zero());
}

#[test]
fn late_counts_whole_days_across_months_years_and_leap_days() {
    let open = PoState::Approved;
    // On the expected date itself: not late; the day after: one day.
    assert!(!is_late(open, Some(date("2026-12-11")), date("2026-12-11")));
    assert_eq!(days_late(open, Some(date("2026-12-11")), date("2026-12-12")), Some(1));
    // Counted in days, never months or years.
    assert_eq!(days_late(open, Some(date("2025-12-11")), date("2026-12-11")), Some(365));
    assert_eq!(
        days_late(open, Some(date("2023-12-11")), date("2026-12-11")),
        Some(1096)
    );
    assert_eq!(days_late(open, Some(date("2028-02-28")), date("2028-03-01")), Some(2));
    assert_eq!(days_late(open, Some(date("2026-12-31")), date("2027-01-01")), Some(1));
    // Far in the future: not late.
    assert_eq!(days_late(open, Some(date("9999-12-31")), date("2026-12-11")), None);
    assert_eq!(days_late(PoState::PartiallyReceived, None, date("2026-12-11")), None);
}

#[laravel::test]
async fn late_days_follow_each_companys_own_midnight(app: Application) -> laravel::Result<()> {
    let World { s, order, .. } = world().await?;
    let mut order = order.clone();
    order.expected_date = Some(date("2026-12-10"));
    let mut manila = s.alpha.clone();
    manila.timezone = "Asia/Manila".to_owned();
    let mut utc = s.alpha.clone();
    utc.timezone = "UTC".to_owned();
    let mut los_angeles = s.alpha.clone();
    los_angeles.timezone = "America/Los_Angeles".to_owned();

    // Manila's midnight to the second: the 11th there, still the 10th in UTC and Los Angeles.
    app.travel_to(at("2026-12-10T16:00:00Z"));
    assert_eq!(purchasing::late_days(&manila, &order), Some(1));
    assert_eq!(purchasing::late_days(&utc, &order), None);
    assert_eq!(purchasing::late_days(&los_angeles, &order), None);
    app.travel_to(at("2026-12-10T15:59:59Z"));
    assert_eq!(purchasing::late_days(&manila, &order), None);

    // UTC midnight: the 11th in UTC and Manila, still the 10th in Los Angeles (21:00 PST is 05:00Z).
    app.travel_to(at("2026-12-11T00:00:00Z"));
    assert_eq!(purchasing::late_days(&utc, &order), Some(1));
    assert_eq!(purchasing::late_days(&los_angeles, &order), None);
    app.travel_to(at("2026-12-11T07:59:59Z"));
    assert_eq!(purchasing::late_days(&los_angeles, &order), None);
    app.travel_to(at("2026-12-11T08:00:00Z"));
    assert_eq!(purchasing::late_days(&los_angeles, &order), Some(1));

    // An empty or unknown zone counts in UTC.
    for zone in ["", "Not/AZone", "Asia/Manila "] {
        let mut broken = s.alpha.clone();
        broken.timezone = zone.to_owned();
        app.travel_to(at("2026-12-10T23:59:59Z"));
        assert_eq!(purchasing::late_days(&broken, &order), None, "{zone:?}");
        app.travel_to(at("2026-12-11T00:00:00Z"));
        assert_eq!(purchasing::late_days(&broken, &order), Some(1), "{zone:?}");
    }

    // Partially received counts too; every other state never does, whatever the date.
    app.travel_to(at("2027-06-01T00:00:00Z"));
    order.state = PoState::PartiallyReceived;
    assert_eq!(purchasing::late_days(&manila, &order), Some(173));
    for state in [
        PoState::Draft,
        PoState::ToApprove,
        PoState::Received,
        PoState::Cancelled,
    ] {
        order.state = state;
        assert_eq!(purchasing::late_days(&manila, &order), None, "{state:?}");
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Inventory: User's access
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_deny_override_still_wins_over_inventory_user(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let no_receive = member_in(&s.alpha, "Nora Noreceive", "nora@receiving.test", &["inventory_user"]).await?;
    let no_view = member_in(&s.alpha, "Vic Noview", "vic@receiving.test", &["inventory_user"]).await?;
    override_permission(&s.alpha, &no_receive, Permission::PurchaseOrdersReceive, false).await?;
    override_permission(&s.alpha, &no_view, Permission::PurchaseOrdersView, false).await?;

    assert!(!holds(&no_receive, &s.alpha, Permission::PurchaseOrdersReceive).await?);
    assert!(holds(&no_receive, &s.alpha, Permission::PurchaseOrdersView).await?);
    assert!(!holds(&no_view, &s.alpha, Permission::PurchaseOrdersView).await?);
    assert!(holds(&no_view, &s.alpha, Permission::PurchaseOrdersReceive).await?);

    // Running the migration again doesn't undo a deny.
    run_migration_grant().await?;
    assert!(!holds(&no_receive, &s.alpha, Permission::PurchaseOrdersReceive).await?);
    assert!(!holds(&no_view, &s.alpha, Permission::PurchaseOrdersView).await?);

    // Inventory: Manager through Inventory: User is denied the same way.
    let manager = member_in(&s.alpha, "Mo Manager", "mo@receiving.test", &["inventory_manager"]).await?;
    override_permission(&s.alpha, &manager, Permission::PurchaseOrdersReceive, false).await?;
    assert!(!holds(&manager, &s.alpha, Permission::PurchaseOrdersReceive).await?);
    Ok(())
}

#[laravel::test]
async fn inventory_access_stays_in_its_own_company(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let alpha_keeper = member_in(&s.alpha, "Ali Keeper", "ali@receiving.test", &["inventory_user"]).await?;
    let beta_keeper = member_in(&s.beta, "Bo Keeper", "bo@receiving.test", &["inventory_user"]).await?;
    // Inventory: User in Beta, nothing in Alpha but membership.
    let both = member_in(&s.beta, "Bea Both", "both@receiving.test", &["inventory_user"]).await?;
    crate::support::join(&s.alpha, &both).await?;

    assert!(holds(&alpha_keeper, &s.alpha, Permission::PurchaseOrdersReceive).await?);
    assert!(!holds(&alpha_keeper, &s.beta, Permission::PurchaseOrdersReceive).await?);
    assert!(!holds(&alpha_keeper, &s.beta, Permission::PurchaseOrdersView).await?);
    assert!(holds(&beta_keeper, &s.beta, Permission::PurchaseOrdersReceive).await?);
    assert!(!holds(&beta_keeper, &s.alpha, Permission::PurchaseOrdersView).await?);
    assert!(holds(&both, &s.beta, Permission::PurchaseOrdersReceive).await?);
    assert!(!holds(&both, &s.alpha, Permission::PurchaseOrdersReceive).await?);
    assert!(!holds(&both, &s.alpha, Permission::PurchaseOrdersView).await?);

    Ok(())
}

#[laravel::test]
async fn the_migration_touches_only_inventory_user_groups(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    take_receiving_from_inventory_users().await?;
    // A custom group in the Inventory app named like the default one, and the Viewer group.
    let custom = audit::transaction(async || {
        create!(Group {
            company_id: s.alpha.id,
            key: None,
            name: "User",
            app: Some("inventory".to_owned()),
            level: 1,
        })
        .await
    })
    .await?;
    let before: Vec<(i64, String)> = GroupPermission::query()
        .get()
        .await?
        .into_iter()
        .map(|row| (row.group_id, row.permission))
        .collect();
    let inventory_users: Vec<i64> = Group::query()
        .filter(Group::key.eq("inventory_user"))
        .get()
        .await?
        .into_iter()
        .map(|group| group.id)
        .collect();
    assert_eq!(inventory_users.len(), 2);

    run_migration_grant().await?;
    run_migration_grant().await?;

    let after: Vec<(i64, String)> = GroupPermission::query()
        .get()
        .await?
        .into_iter()
        .map(|row| (row.group_id, row.permission))
        .collect();
    let mut added: Vec<(i64, String)> = after.iter().filter(|row| !before.contains(row)).cloned().collect();
    added.sort();
    let mut expected: Vec<(i64, String)> = inventory_users
        .iter()
        .flat_map(|id| {
            [
                (*id, "purchase-orders:receive".to_owned()),
                (*id, "purchase-orders:view".to_owned()),
            ]
        })
        .collect();
    expected.sort();
    assert_eq!(added, expected);
    assert!(before.iter().all(|row| after.contains(row)));
    assert!(!after.iter().any(|(group_id, _)| *group_id == custom.id));
    Ok(())
}

#[laravel::test]
async fn the_migration_keeps_whatever_else_an_inventory_user_group_was_given(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // An administrator already gave the group View but not Receive.
    db::query!(
        "delete from group_permissions where permission = 'purchase-orders:receive' \
         and group_id in (select id from groups where key = 'inventory_user')"
    )
    .statement()
    .await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@receiving.test", &["inventory_user"]).await?;
    assert!(holds(&keeper, &s.alpha, Permission::PurchaseOrdersView).await?);
    assert!(!holds(&keeper, &s.alpha, Permission::PurchaseOrdersReceive).await?);

    run_migration_grant().await?;

    assert!(holds(&keeper, &s.alpha, Permission::PurchaseOrdersReceive).await?);
    let group = crate::support::group(&s.alpha, "inventory_user").await?;
    let views = GroupPermission::query()
        .filter(GroupPermission::group_id.eq(group.id) & GroupPermission::permission.eq("purchase-orders:view"))
        .count()
        .await?;
    assert_eq!(views, 1);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The tolerance in History
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn every_tolerance_change_reads_with_2_decimals_and_no_op_saves_write_nothing(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut alpha = Company::find_or_fail(s.alpha.id).await?;
    let last = async || {
        AuditLog::query()
            .filter(AuditLog::record_type.eq("company") & AuditLog::record_id.eq(s.alpha.id))
            .order_by(AuditLog::id.desc())
            .first_or_fail()
            .await
            .expect("an entry")
    };
    let count = async || entries("company", s.alpha.id).await.expect("entries").len();

    set_tolerance(&mut alpha, "2.5").await?;
    assert_eq!(changes(&last().await), tolerance_change("0.00", "2.50"));
    let after_first = count().await;

    // The same value at another scale changes nothing.
    let mut alpha = Company::find_or_fail(s.alpha.id).await?;
    set_tolerance(&mut alpha, "2.50").await?;
    set_tolerance(&mut alpha, "2.500").await?;
    let mut alpha = Company::find_or_fail(s.alpha.id).await?;
    set_tolerance(&mut alpha, "2.5").await?;
    assert_eq!(count().await, after_first);

    // Extra decimals are logged the way they're stored: 2.555 as 2.56.
    let mut alpha = Company::find_or_fail(s.alpha.id).await?;
    set_tolerance(&mut alpha, "2.555").await?;
    assert_eq!(changes(&last().await), tolerance_change("2.50", "2.56"));
    assert_eq!(
        Company::find_or_fail(s.alpha.id).await?.receipt_tolerance.to_string(),
        "2.56"
    );

    // Back to 0 reads "0.00", not empty; up to 100 reads "100.00".
    let mut alpha = Company::find_or_fail(s.alpha.id).await?;
    set_tolerance(&mut alpha, "0").await?;
    assert_eq!(changes(&last().await), tolerance_change("2.56", "0.00"));
    let mut alpha = Company::find_or_fail(s.alpha.id).await?;
    set_tolerance(&mut alpha, "100").await?;
    assert_eq!(changes(&last().await), tolerance_change("0.00", "100.00"));

    // A failed save (refused by the check) writes nothing.
    let before_failure = count().await;
    let mut alpha = Company::find_or_fail(s.alpha.id).await?;
    assert!(check_violation(set_tolerance(&mut alpha, "100.01").await));
    assert_eq!(count().await, before_failure);

    // Settings → Company's History aside shows it in Alpha, and Beta's shows nothing of it.
    let admin = member_in(&s.alpha, "Ada Admin", "ada@receiving.test", &[access::ADMINISTRATOR]).await?;
    let history = page_history(&app, &admin, "/alpha/settings/company".to_owned()).await;
    assert_eq!(history[0]["changes"][0]["field"], "Over-receipt tolerance (%)");
    assert_eq!(history[0]["changes"][0]["old"], "0.00");
    assert_eq!(history[0]["changes"][0]["new"], "100.00");
    let beta_admin = member_in(&s.beta, "Bert Admin", "bert@receiving.test", &[access::ADMINISTRATOR]).await?;
    let beta_history = page_history(&app, &beta_admin, "/beta/settings/company".to_owned()).await;
    assert!(
        beta_history
            .iter()
            .flat_map(|entry| entry["changes"].as_array().cloned().unwrap_or_default())
            .all(|change| change["field"] != "Over-receipt tolerance (%)")
    );
    // Beta's own tolerance is untouched.
    assert!(Company::find_or_fail(s.beta.id).await?.receipt_tolerance.is_zero());
    Ok(())
}

#[laravel::test]
async fn a_company_created_with_a_tolerance_logs_it(_app: Application) -> laravel::Result<()> {
    let gamma = audit::transaction(async || {
        create!(Company::factory() {
            name: "Gamma",
            code: "gamma",
            receipt_tolerance: d("2")
        })
        .await
    })
    .await?;

    let logged: Vec<_> = entries("company", gamma.id)
        .await?
        .iter()
        .flat_map(changes)
        .filter(|(field, ..)| field == "Over-receipt tolerance (%)")
        .collect();
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0].2.as_deref(), Some("2.00"));
    Ok(())
}

#[test]
fn the_receiving_events_have_their_labels() {
    assert_eq!(audit::event_label("po.received"), "Received");
    assert_eq!(audit::event_label("po.closed"), "Closed");
}

// ---------------------------------------------------------------------------------------------
// Routes: never reached by guests or other companies; the PO page offers nothing yet
// ---------------------------------------------------------------------------------------------

fn get_urls(code: &str, order_id: i64, receipt_id: i64) -> Vec<String> {
    vec![
        format!("/{code}/receipts"),
        format!("/{code}/receipts/export"),
        format!("/{code}/receipts/{receipt_id}"),
        format!("/{code}/purchase-orders/{order_id}/receipts/create"),
    ]
}

fn post_urls(code: &str, order_id: i64) -> Vec<String> {
    vec![
        format!("/{code}/purchase-orders/{order_id}/receipts"),
        format!("/{code}/purchase-orders/{order_id}/closure"),
    ]
}

#[laravel::test]
async fn guests_never_reach_the_receiving_routes(app: Application) -> laravel::Result<()> {
    let World { s, order, .. } = world().await?;
    let stock = main_location(&s.alpha).await?;
    let receipt = raw_receipt(s.alpha.id, order.id, stock.id, "RCPT2600001").await?;

    for url in get_urls("alpha", order.id, receipt.id) {
        let response = app.get(&url).await;
        let status = response.status().as_u16();
        assert!(status == 302 || status == 401, "GET {url} as a guest: {status}");
        if status == 302 {
            response.assert_redirect_to("/login");
        }
    }
    for url in post_urls("alpha", order.id) {
        let status = app.post(&url).json(serde_json::json!({})).await.status().as_u16();
        assert!(status == 302 || status == 401, "POST {url} as a guest: {status}");
    }
    Ok(())
}

#[laravel::test]
async fn other_companies_never_reach_the_receiving_routes(app: Application) -> laravel::Result<()> {
    let World {
        s, acme, bolt, order, ..
    } = world().await?;
    let alpha_stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    let receipt = raw_receipt(s.alpha.id, order.id, alpha_stock.id, "RCPT2600001").await?;
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "1")]).await?;
    let beta_receipt = raw_receipt(s.beta.id, beta_order.id, beta_stock.id, "RCPT2600001").await?;
    // Holds everything receiving needs, in Alpha only.
    let alpha_buyer = member_in(
        &s.alpha,
        "Pia Purchaser",
        "pia@receiving.test",
        &["purchase_manager", "inventory_manager"],
    )
    .await?;

    // Beta's URLs as an Alpha-only member: refused by membership.
    for url in get_urls("beta", beta_order.id, beta_receipt.id) {
        let status = app.get(&url).acting_as(&alpha_buyer).await.status().as_u16();
        assert_eq!(status, 403, "GET {url}");
    }
    for url in post_urls("beta", beta_order.id) {
        let status = app
            .post(&url)
            .acting_as(&alpha_buyer)
            .json(serde_json::json!({}))
            .await
            .status()
            .as_u16();
        assert_eq!(status, 403, "POST {url}");
    }

    // Beta's receipt and PO through Alpha's URLs: not found.
    for url in get_urls("alpha", beta_order.id, beta_receipt.id).into_iter().skip(2) {
        app.get(&url).acting_as(&alpha_buyer).await.assert_not_found();
    }
    for url in post_urls("alpha", beta_order.id) {
        app.post(&url)
            .acting_as(&alpha_buyer)
            .json(serde_json::json!({}))
            .await
            .assert_not_found();
    }

    // Alpha's receipt through Beta's URL as a Beta member, and a receipt id that doesn't exist.
    app.get(format!("/beta/receipts/{}", receipt.id))
        .acting_as(&s.beta_user)
        .await
        .assert_not_found();
    app.get(format!("/alpha/receipts/{}", i64::MAX))
        .acting_as(&alpha_buyer)
        .await
        .assert_not_found();
    app.get("/alpha/receipts/not-a-number")
        .acting_as(&alpha_buyer)
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test]
async fn the_po_page_offers_no_receiving_until_slice_6(app: Application) -> laravel::Result<()> {
    let World { s, order, .. } = world().await?;
    let buyer = member_in(
        &s.alpha,
        "Pia Purchaser",
        "pia@receiving.test",
        &["purchase_manager", "inventory_user"],
    )
    .await?;

    let response = app
        .get(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .await;
    let page = response.assert_ok().assert_inertia();
    let page = page.load_deferred_props().await;
    for prop in ["can.receive", "receipts", "received"] {
        assert!(page.prop(prop).is_none(), "{prop} is on the PO page before slice 6");
    }
    Ok(())
}

#[laravel::test]
async fn the_migrations_history_reads_like_the_apps_own_group_entries(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let users = crate::support::group(&s.alpha, "inventory_user").await?;
    // The group holds every permission but Receive, so the entry names every label.
    db::query!("delete from group_permissions where group_id = {users.id} and permission = 'purchase-orders:receive'")
        .statement()
        .await?;
    for permission in Permission::ALL {
        let name = permission.name();
        db::query!(
            "insert into group_permissions (group_id, permission) values ({users.id}, {name}) \
             on conflict do nothing"
        )
        .statement()
        .await?;
    }
    db::query!("delete from group_permissions where group_id = {users.id} and permission = 'purchase-orders:receive'")
        .statement()
        .await?;
    let before = entries("group", users.id).await?.len();

    run_migration_grant().await?;
    run_migration_grant().await?;

    let logged = entries("group", users.id).await?;
    assert_eq!(logged.len(), before + 1, "a second run logs nothing");
    let entry = logged.last().expect("an entry");
    assert_eq!(entry.event, "group.changed");
    assert_eq!(entry.record_label, "Inventory: User");
    assert_eq!(entry.user_name, "System");
    let all: Vec<&str> = Permission::ALL.iter().map(|p| p.label()).collect();
    let without_receive: Vec<&str> = Permission::ALL
        .iter()
        .filter(|p| **p != Permission::PurchaseOrdersReceive)
        .map(|p| p.label())
        .collect();
    assert_eq!(entry.changes.0[0].field, "Permissions");
    assert_eq!(
        entry.changes.0[0].old.as_deref(),
        Some(without_receive.join(", ").as_str())
    );
    assert_eq!(entry.changes.0[0].new.as_deref(), Some(all.join(", ").as_str()));
    Ok(())
}
