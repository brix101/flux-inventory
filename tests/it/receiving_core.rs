//! Sprint 15 slice 1, receiving core: the receiving tables' defaults, checks and keys (company
//! isolation through composite keys, the Service check), the `late` notification kind, Inventory:
//! User's new default access in new and existing companies, the tolerance's history label, the
//! late days in the company's timezone, and the receiving routes answering 404 until their slices.

use crate::support::{
    TwoCompanies, approved_po, entries, group, location, main_location, main_warehouse, member_in, po_line, po_lines,
    product, purchase_order, receive, set_po_state, supplier, two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::models::{
    AuditLog, Company, GroupPermission, Location, Notification, NotificationData, NotificationKind, Partner, PoState,
    Product, ProductType, PurchaseOrder, PurchaseOrderLine, Receipt, ReceiptLine, StockMove, Unit, User,
};
use app::purchasing;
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

/// Two companies, Acme Supply, a Hex bolt M8 in pcs and an approved Alpha PO for 10 of it.
struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
    order: PurchaseOrder,
    line: PurchaseOrderLine,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "12")]).await?;
    let line = po_lines(&order).await?.remove(0);
    Ok(Setup {
        s,
        acme,
        bolt,
        order,
        line,
    })
}

/// A receipt row written straight to the table.
async fn raw_receipt(company: &Company, order_id: i64, location_id: i64, number: &str) -> laravel::Result<Receipt> {
    audit::transaction(async || {
        create!(Receipt {
            company_id: company.id,
            number: number,
            purchase_order_id: order_id,
            location_id: location_id,
            received_at: laravel::now().timestamp(),
        })
        .await
    })
    .await
}

/// A receipt line row written straight to the table: `stock` is the stock quantity, cost and
/// move, or `None` for a Service line.
async fn raw_line(
    receipt: &Receipt,
    order_id: i64,
    line: &PurchaseOrderLine,
    quantity: &str,
    stock: Option<(Option<&str>, Option<&str>, Option<i64>)>,
) -> laravel::Result<ReceiptLine> {
    let (stock_quantity, unit_cost, stock_move_id) = stock.unwrap_or((None, None, None));
    audit::transaction(async || {
        create!(ReceiptLine {
            company_id: receipt.company_id,
            receipt_id: receipt.id,
            purchase_order_id: order_id,
            purchase_order_line_id: line.id,
            product_id: line.product_id,
            quantity: d(quantity),
            unit_id: line.unit_id,
            unit_factor: line.unit_factor.clone(),
            stock_quantity: stock_quantity.map(d),
            unit_cost: unit_cost.map(d),
            stock_move_id: stock_move_id,
        })
        .await
    })
    .await
}

// ---------------------------------------------------------------------------------------------
// Defaults
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn new_rows_start_with_no_tolerance_and_nothing_closed(_app: Application) -> laravel::Result<()> {
    let Setup { s, order, .. } = setup().await?;

    let alpha = Company::find_or_fail(s.alpha.id).await?;
    assert!(alpha.receipt_tolerance.is_zero());
    assert_eq!(alpha.receipt_tolerance.to_string(), "0.00");

    let order = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(order.closed_by, None);
    assert_eq!(order.closed_at, None);
    assert_eq!(order.late_notified_for, None);

    // A new company's created entry leaves the default tolerance out.
    let created = entries("company", s.alpha.id).await?;
    assert!(
        created
            .iter()
            .flat_map(|entry| entry.changes.0.iter())
            .all(|change| change.field != "Over-receipt tolerance (%)")
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Checks and keys
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_tolerance_stays_between_0_and_100(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let set = async |tolerance: &str| {
        let mut company = s.alpha.clone();
        audit::transaction(async || {
            update!(company {
                receipt_tolerance: d(tolerance)
            })
            .await
        })
        .await
    };

    assert!(check_violation(set("-0.01").await));
    assert!(check_violation(set("100.01").await));
    set("100").await?;
    set("0").await?;
    set("2.5").await?;
    assert_eq!(
        Company::find_or_fail(s.alpha.id).await?.receipt_tolerance.to_string(),
        "2.50"
    );

    Ok(())
}

#[laravel::test]
async fn the_tolerance_is_logged_with_its_label_and_2_decimals(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut company = s.alpha.clone();
    audit::transaction(async || {
        update!(company {
            receipt_tolerance: d("2")
        })
        .await
    })
    .await?;

    let last = AuditLog::query()
        .filter(AuditLog::record_type.eq("company") & AuditLog::record_id.eq(s.alpha.id))
        .order_by(AuditLog::id.desc())
        .first_or_fail()
        .await?;
    let changes: Vec<(String, Option<String>, Option<String>)> = last
        .changes
        .0
        .iter()
        .map(|c| (c.field.clone(), c.old.clone(), c.new.clone()))
        .collect();
    assert_eq!(
        changes,
        [(
            "Over-receipt tolerance (%)".to_owned(),
            Some("0.00".to_owned()),
            Some("2.00".to_owned())
        )]
    );

    Ok(())
}

#[laravel::test]
async fn receipts_hold_their_po_and_location_to_the_company(_app: Application) -> laravel::Result<()> {
    let Setup {
        s, acme, bolt, order, ..
    } = setup().await?;
    let alpha_stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "1")]).await?;

    // Another company's location or PO.
    assert!(key_violation(
        raw_receipt(&s.alpha, order.id, beta_stock.id, "RCPT2600001").await
    ));
    assert!(key_violation(
        raw_receipt(&s.alpha, beta_order.id, alpha_stock.id, "RCPT2600001").await
    ));

    // Numbers are unique per company only, and never blank.
    let first = raw_receipt(&s.alpha, order.id, alpha_stock.id, "RCPT2600001").await?;
    assert_eq!(first.supplier_reference, None);
    assert!(unique_violation(
        raw_receipt(&s.alpha, order.id, alpha_stock.id, "RCPT2600001").await
    ));
    raw_receipt(&s.beta, beta_order.id, beta_stock.id, "RCPT2600001").await?;
    assert!(check_violation(
        raw_receipt(&s.alpha, order.id, alpha_stock.id, " ").await
    ));

    // Reached from the company and the PO.
    assert_eq!(s.alpha.receipts().count().await?, 1);
    assert_eq!(order.receipts().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn receipt_lines_stay_on_their_receipts_po(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        order,
        line,
    } = setup().await?;
    let stock = main_location(&s.alpha).await?;
    let receipt = raw_receipt(&s.alpha, order.id, stock.id, "RCPT2600001").await?;

    // A line of another Alpha PO, through either PO id.
    let other = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "5", "1")]).await?;
    let other_line = po_lines(&other).await?.remove(0);
    assert!(key_violation(
        raw_line(&receipt, order.id, &other_line, "1", None).await
    ));
    assert!(key_violation(
        raw_line(&receipt, other.id, &other_line, "1", None).await
    ));

    // A Beta PO's line.
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "1")]).await?;
    let beta_line = po_lines(&beta_order).await?.remove(0);
    assert!(key_violation(
        raw_line(&receipt, beta_order.id, &beta_line, "1", None).await
    ));

    // The PO line's own product and unit, never others.
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let mut other_product = line.clone();
    other_product.product_id = nut.id;
    assert!(key_violation(
        raw_line(&receipt, order.id, &other_product, "1", None).await
    ));
    let mut other_unit = line.clone();
    other_unit.unit_id = if line.unit_id == Unit::PCS { Unit::KG } else { Unit::PCS };
    assert!(key_violation(
        raw_line(&receipt, order.id, &other_unit, "1", None).await
    ));

    // Once per receipt; another receipt may take the same PO line again.
    raw_line(&receipt, order.id, &line, "6", None).await?;
    assert!(unique_violation(raw_line(&receipt, order.id, &line, "1", None).await));
    let second = raw_receipt(&s.alpha, order.id, stock.id, "RCPT2600002").await?;
    raw_line(&second, order.id, &line, "4", None).await?;
    assert_eq!(receipt.lines().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn a_line_has_its_stock_quantity_cost_and_move_together(_app: Application) -> laravel::Result<()> {
    let Setup {
        s, bolt, order, line, ..
    } = setup().await?;
    let stock = main_location(&s.alpha).await?;
    let receipt = raw_receipt(&s.alpha, order.id, stock.id, "RCPT2600001").await?;
    let moved = receive(&s.alpha, &bolt, &stock, "6", "12").await?;

    let with = async |quantity: &str, stock: (Option<&str>, Option<&str>, Option<i64>)| {
        let result = raw_line(&receipt, order.id, &line, quantity, Some(stock)).await;
        if let Ok(saved) = &result {
            // Keep the receipt free for the next case.
            let saved = saved.clone();
            audit::transaction(async || saved.delete().await).await?;
        }
        result
    };

    // Quantity above 0.
    assert!(check_violation(with("0", (None, None, None)).await));
    assert!(check_violation(with("-1", (None, None, None)).await));
    // Some of the three without the others.
    assert!(check_violation(with("6", (Some("6"), None, None)).await));
    assert!(check_violation(with("6", (Some("6"), Some("12"), None)).await));
    assert!(check_violation(with("6", (None, Some("12"), Some(moved.id))).await));
    assert!(check_violation(with("6", (None, None, Some(moved.id))).await));
    // A stock quantity above 0 and a cost of 0 or more.
    assert!(check_violation(
        with("6", (Some("0"), Some("12"), Some(moved.id))).await
    ));
    assert!(check_violation(
        with("6", (Some("6"), Some("-0.0001"), Some(moved.id))).await
    ));
    // All three, or none (a Service line).
    with("6", (Some("6"), Some("0"), Some(moved.id))).await?;
    with("6", (None, None, None)).await?;

    // The unit factor converts by a positive number.
    let mut zero_factor = line.clone();
    zero_factor.unit_factor = d("0");
    assert!(check_violation(
        raw_line(&receipt, order.id, &zero_factor, "1", None).await
    ));

    Ok(())
}

#[laravel::test]
async fn a_receipt_line_takes_its_own_company_move_once(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        order,
        line,
    } = setup().await?;
    let stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    let beta_move: StockMove = receive(&s.beta, &bolt, &beta_stock, "1", "1").await?;
    let alpha_move = receive(&s.alpha, &bolt, &stock, "6", "12").await?;
    let receipt = raw_receipt(&s.alpha, order.id, stock.id, "RCPT2600001").await?;

    let stocked = |move_id: i64| Some((Some("6"), Some("12"), Some(move_id)));
    assert!(key_violation(
        raw_line(&receipt, order.id, &line, "6", stocked(beta_move.id)).await
    ));
    raw_line(&receipt, order.id, &line, "6", stocked(alpha_move.id)).await?;

    // The same move can't stand for a second line.
    let other = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "5", "1")]).await?;
    let other_line = po_lines(&other).await?.remove(0);
    let other_receipt = raw_receipt(&s.alpha, other.id, stock.id, "RCPT2600002").await?;
    assert!(unique_violation(
        raw_line(&other_receipt, other.id, &other_line, "6", stocked(alpha_move.id)).await
    ));

    Ok(())
}

#[laravel::test]
async fn only_a_received_po_is_closed(_app: Application) -> laravel::Result<()> {
    let Setup { s, order, .. } = setup().await?;
    let close = async |order: &PurchaseOrder, by: Option<i64>, closed: Option<Timestamp>| {
        let mut order = order.clone();
        audit::transaction(async || {
            update!(order {
                closed_by: by,
                closed_at: closed
            })
            .await
        })
        .await
    };
    let now = Some(laravel::now().timestamp());

    assert!(check_violation(close(&order, None, now).await));
    let partly = set_po_state(&order, PoState::PartiallyReceived).await?;
    assert!(check_violation(close(&partly, Some(s.alpha_user.id), now).await));

    let received = set_po_state(&order, PoState::Received).await?;
    assert!(check_violation(close(&received, Some(s.alpha_user.id), None).await));
    close(&received, Some(s.alpha_user.id), now).await?;
    let stored = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(stored.closed_by, Some(s.alpha_user.id));
    assert!(stored.closed_at.is_some());

    Ok(())
}

#[laravel::test]
async fn setting_late_notified_for_writes_no_history(_app: Application) -> laravel::Result<()> {
    let Setup { order, .. } = setup().await?;
    let before = entries(PurchaseOrder::RECORD_TYPE, order.id).await?.len();

    let mut order = order.clone();
    let date: Date = "2026-12-10".parse().expect("a date");
    audit::transaction(async || {
        update!(order {
            late_notified_for: Some(date)
        })
        .await
    })
    .await?;

    assert_eq!(
        PurchaseOrder::find_or_fail(order.id).await?.late_notified_for,
        Some(date)
    );
    assert_eq!(entries(PurchaseOrder::RECORD_TYPE, order.id).await?.len(), before);

    Ok(())
}

#[laravel::test]
async fn a_late_notification_keeps_its_supplier_and_date(_app: Application) -> laravel::Result<()> {
    let Setup { s, order, .. } = setup().await?;
    let expected: Date = "2026-12-10".parse().expect("a date");

    let sent = create!(Notification {
        user_id: s.alpha_user.id,
        company_id: s.alpha.id,
        kind: NotificationKind::Late,
        actor_id: None,
        actor_name: "System",
        record_type: RecordType::PurchaseOrder,
        record_id: order.id,
        data: Json(NotificationData {
            number: Some(order.number.clone()),
            supplier: Some("Acme Supply".to_owned()),
            expected_date: Some(expected),
            ..NotificationData::default()
        }),
        created_at: laravel::now().timestamp(),
    })
    .await?;

    let stored = Notification::find_or_fail(sent.id).await?;
    assert_eq!(stored.kind, NotificationKind::Late);
    assert_eq!(stored.data.0.supplier.as_deref(), Some("Acme Supply"));
    assert_eq!(stored.data.0.expected_date, Some(expected));
    assert_eq!(
        serde_json::to_value(&stored.data.0).expect("json")["expectedDate"],
        "2026-12-10"
    );

    Ok(())
}

#[laravel::test]
async fn a_location_with_a_receipt_but_no_move_cannot_be_deleted(app: Application) -> laravel::Result<()> {
    let Setup { s, order, line, .. } = setup().await?;
    let dock = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Dock").await?;
    // A receipt of Services only: a line with no stock quantity, cost or move.
    let receipt = raw_receipt(&s.alpha, order.id, dock.id, "RCPT2600001").await?;
    raw_line(&receipt, order.id, &line, "1", None).await?;
    assert!(!StockMove::query().exists().await?);
    let manager = member_in(&s.alpha, "Max Manager", "max@receiving.test", &["inventory_manager"]).await?;

    app.delete(format!("/alpha/locations/{}", dock.id))
        .acting_as(&manager)
        .json(serde_json::json!({}))
        .await
        .assert_invalid(&["location"]);
    assert!(Location::query().filter(Location::id.eq(dock.id)).exists().await?);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Inventory: User receives against POs (decided 2026-12-11)
// ---------------------------------------------------------------------------------------------

async fn holds(user: &User, company: &Company, permission: Permission) -> laravel::Result<bool> {
    Ok(access::fresh_grants(company.id, user.id).await?.allows(permission))
}

async fn inventory_user_permissions(company: &Company) -> laravel::Result<Vec<String>> {
    let group = group(company, "inventory_user").await?;
    let mut permissions: Vec<String> = GroupPermission::query()
        .filter(GroupPermission::group_id.eq(group.id))
        .get()
        .await?
        .into_iter()
        .map(|row| row.permission)
        .filter(|permission| permission.starts_with("purchase-orders:"))
        .collect();
    permissions.sort();
    Ok(permissions)
}

#[laravel::test]
async fn a_new_companys_inventory_user_views_and_receives_pos(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@receiving.test", &["inventory_user"]).await?;

    assert_eq!(
        inventory_user_permissions(&s.alpha).await?,
        ["purchase-orders:receive", "purchase-orders:view"]
    );
    assert!(holds(&keeper, &s.alpha, Permission::PurchaseOrdersView).await?);
    assert!(holds(&keeper, &s.alpha, Permission::PurchaseOrdersReceive).await?);
    // Nothing else of Purchase.
    for permission in [
        Permission::PurchaseOrdersCreate,
        Permission::PurchaseOrdersEdit,
        Permission::PurchaseOrdersCancel,
        Permission::PurchaseOrdersApprove,
    ] {
        assert!(!holds(&keeper, &s.alpha, permission).await?, "{permission:?}");
    }
    // Not in another company.
    assert!(!holds(&keeper, &s.beta, Permission::PurchaseOrdersView).await?);

    // Inventory: Manager gets them through Inventory: User.
    let manager = member_in(&s.alpha, "Max Manager", "max@receiving.test", &["inventory_manager"]).await?;
    assert!(holds(&manager, &s.alpha, Permission::PurchaseOrdersReceive).await?);

    Ok(())
}

/// A group's permissions as an admin's change shows them in History: labels in `Permission` order.
async fn permission_labels(group_id: i64) -> laravel::Result<Option<String>> {
    let mut held: Vec<Permission> = GroupPermission::query()
        .filter(GroupPermission::group_id.eq(group_id))
        .get()
        .await?
        .iter()
        .filter_map(|row| Permission::from_name(&row.permission))
        .collect();
    held.sort();
    let labels: Vec<&str> = held.iter().map(|permission| permission.label()).collect();
    Ok((!labels.is_empty()).then(|| labels.join(", ")))
}

#[laravel::test]
async fn the_migration_gives_existing_inventory_users_view_and_receive(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Existing companies, as before the migration: Inventory: User without them.
    db::query!(
        "delete from group_permissions where permission in ('purchase-orders:view', 'purchase-orders:receive') \
         and group_id in (select id from groups where key = 'inventory_user')"
    )
    .statement()
    .await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@receiving.test", &["inventory_user"]).await?;
    assert!(!holds(&keeper, &s.alpha, Permission::PurchaseOrdersReceive).await?);
    let purchase_manager = group(&s.alpha, "purchase_manager").await?;
    let manager_before = GroupPermission::query()
        .filter(GroupPermission::group_id.eq(purchase_manager.id))
        .count()
        .await?;
    let alpha_users = group(&s.alpha, "inventory_user").await?;
    let beta_users = group(&s.beta, "inventory_user").await?;
    let alpha_before = permission_labels(alpha_users.id).await?;
    let beta_before = permission_labels(beta_users.id).await?;
    let history_before = AuditLog::query().count().await?;

    let mut tx = db::begin().await?;
    access::grant_receiving_to_inventory_users(&mut tx).await?;
    tx.commit().await?;

    for company in [&s.alpha, &s.beta] {
        assert_eq!(
            inventory_user_permissions(company).await?,
            ["purchase-orders:receive", "purchase-orders:view"]
        );
    }
    assert!(holds(&keeper, &s.alpha, Permission::PurchaseOrdersView).await?);
    assert!(holds(&keeper, &s.alpha, Permission::PurchaseOrdersReceive).await?);
    // Other groups are untouched.
    assert_eq!(
        GroupPermission::query()
            .filter(GroupPermission::group_id.eq(purchase_manager.id))
            .count()
            .await?,
        manager_before
    );

    // One System entry per changed group, reading as an admin's change would.
    assert_eq!(AuditLog::query().count().await?, history_before + 2);
    for (company, users, before) in [
        (&s.alpha, &alpha_users, alpha_before),
        (&s.beta, &beta_users, beta_before),
    ] {
        let log = entries("group", users.id).await?.pop().expect("an entry");
        assert_eq!(log.event, "group.changed");
        assert_eq!(log.user_id, None);
        assert_eq!(log.user_name, "System");
        assert_eq!(log.company_id, Some(company.id));
        assert_eq!((log.subject_type.as_str(), log.subject_id), ("group", users.id));
        assert_eq!(log.record_label, "Inventory: User");
        let after = permission_labels(users.id).await?;
        assert!(
            after
                .as_deref()
                .is_some_and(|text| text.contains("Receive purchase orders"))
        );
        assert_eq!(log.changes.0.len(), 1);
        let change = &log.changes.0[0];
        assert_eq!(change.field, "Permissions");
        assert_eq!(change.old, before);
        assert_eq!(change.new, after);
    }

    // Running it again changes and logs nothing.
    let mut tx = db::begin().await?;
    access::grant_receiving_to_inventory_users(&mut tx).await?;
    tx.commit().await?;
    assert_eq!(
        inventory_user_permissions(&s.alpha).await?,
        ["purchase-orders:receive", "purchase-orders:view"]
    );
    assert_eq!(AuditLog::query().count().await?, history_before + 2);

    Ok(())
}

#[laravel::test]
async fn the_migration_logs_only_the_groups_it_changes(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Alpha's group already receives (a new company's default); Beta's only views.
    db::query!(
        "delete from group_permissions where permission = 'purchase-orders:receive' \
         and group_id in (select g.id from groups g join companies c on c.id = g.company_id \
         where g.key = 'inventory_user' and c.code = 'beta')"
    )
    .statement()
    .await?;
    let alpha_users = group(&s.alpha, "inventory_user").await?;
    let beta_users = group(&s.beta, "inventory_user").await?;
    let alpha_entries = entries("group", alpha_users.id).await?.len();
    let beta_before = permission_labels(beta_users.id).await?;
    let history_before = AuditLog::query().count().await?;

    let mut tx = db::begin().await?;
    access::grant_receiving_to_inventory_users(&mut tx).await?;
    tx.commit().await?;

    assert_eq!(AuditLog::query().count().await?, history_before + 1);
    assert_eq!(entries("group", alpha_users.id).await?.len(), alpha_entries);
    let log = entries("group", beta_users.id).await?.pop().expect("an entry");
    assert_eq!(log.changes.0[0].old, beta_before);
    assert_eq!(log.changes.0[0].new, permission_labels(beta_users.id).await?);
    assert_eq!(
        inventory_user_permissions(&s.beta).await?,
        ["purchase-orders:receive", "purchase-orders:view"]
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Late days in the company's timezone
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn late_days_count_in_the_companys_own_date(app: Application) -> laravel::Result<()> {
    let Setup { s, order, .. } = setup().await?;
    let expected: Date = "2026-12-10".parse().expect("a date");
    let mut order = order.clone();
    audit::transaction(async || {
        update!(order {
            expected_date: Some(expected)
        })
        .await
    })
    .await?;
    let mut alpha = s.alpha.clone();

    // 16:30 UTC on the 10th is 00:30 on the 11th in Manila: late by a day there, while it's still
    // the 10th in UTC.
    app.travel_to(at("2026-12-10T16:30:00Z"));
    assert_eq!(alpha.timezone, "Asia/Manila");
    assert_eq!(purchasing::late_days(&alpha, &order), Some(1));
    // An invalid zone counts in UTC.
    alpha.timezone = "Not/AZone".to_owned();
    assert_eq!(purchasing::late_days(&alpha, &order), None);
    alpha.timezone = "Asia/Manila".to_owned();

    // Just before Manila midnight: still due today.
    app.travel_to(at("2026-12-10T15:59:00Z"));
    assert_eq!(purchasing::late_days(&alpha, &order), None);

    app.travel_to(at("2026-12-13T02:00:00Z"));
    assert_eq!(purchasing::late_days(&alpha, &order), Some(3));
    // A draft, received or cancelled PO is never late.
    for state in [
        PoState::Draft,
        PoState::ToApprove,
        PoState::Received,
        PoState::Cancelled,
    ] {
        order.state = state;
        assert_eq!(purchasing::late_days(&alpha, &order), None, "{state:?}");
    }

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Helpers on real lines
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_plan_examples_hold_on_real_units(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let order = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "5", "250.00").in_unit(box_of_100.id)],
    )
    .await?;
    let line = po_lines(&order).await?.remove(0);
    let pcs = Unit::find_or_fail(bolt.stock_unit_id).await?;

    // 5 × Box of 100 is 500 pcs at 2.5000 from 250.00 a box.
    assert_eq!(
        purchasing::line_to_stock(&line.quantity, &line.unit_factor, &pcs.factor).to_string(),
        "500.000"
    );
    assert_eq!(
        purchasing::cost_per_stock_unit(&line.unit_price, &line.unit_factor, &pcs.factor).to_string(),
        "2.5000"
    );
    // 100 kg at 2% → 102.
    assert_eq!(purchasing::receipt_cap(&d("100"), &d("2")), d("102"));
    assert_eq!(bolt.product_type, ProductType::Stocked);

    Ok(())
}
