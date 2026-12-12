//! Sprint 14 slice 1, purchasing core: the tester's edge cases on top of `purchasing_core`.
//! Approval limits through implied groups, overrides and the bulk loader; rounding where half up
//! and half even differ; still to receive and purchased in stock units, per state and company;
//! used by (active companies only, once); the type and stock unit guard; units in use; the Audit
//! log for every combination of `purchase-orders:view` and `suppliers:view` (list, filters,
//! actors, export); the product History without `suppliers:view`; purchase orders as records from
//! another company; composite keys and database checks.

use std::collections::BTreeMap;

use crate::support::{
    TwoCompanies, edit_form, gamma, join, main_location, manager_of, member_in, page_history, po_line, product,
    purchase_order, put_in_groups, receive, set_po_state, supplier, supplier_price, two_companies,
};
use app::access::{self, ApprovalLimit, Permission};
use app::audit;
use app::http::handlers::settings::audit_exports;
use app::http::handlers::settings::audit_logs::{AuditFilters, Visible};
use app::models::{
    Approval, ApprovalState, Company, CompanyProduct, Group, GroupUser, NotificationData, NotificationKind, Partner,
    PoState, Product, ProductType, PurchaseOrder, PurchaseOrderLine, SupplierPrice, Unit, User,
};
use app::notifications;
use app::purchasing;
use app::records::{RecordType, Target};
use laravel::db::{self, Json};
use laravel::model::{create, joined, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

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

struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
    box_of_100: Unit,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    Ok(Setup {
        s,
        acme,
        bolt,
        box_of_100,
    })
}

/// A custom group with these permissions and PO approval limit.
async fn custom_group(
    company: &Company,
    name: &str,
    permissions: &[Permission],
    limit: Option<&str>,
) -> laravel::Result<Group> {
    audit::transaction(async || {
        let group = create!(Group {
            company_id: company.id,
            name: name,
            app: Some("purchase"),
            level: 9,
            po_approval_limit: limit.map(d),
        })
        .await?;
        access::set_group_permissions(&group, permissions).await?;
        Ok(group)
    })
    .await
}

async fn implies(group: &Group, implied: &[&Group]) -> laravel::Result<()> {
    let ids: Vec<i64> = implied.iter().map(|g| g.id).collect();
    audit::transaction(async || access::set_group_implies(group, &ids).await).await
}

async fn add_to(group: &Group, user: &User) -> laravel::Result<()> {
    group
        .users()
        .attach((
            user,
            joined!(GroupUser {
                company_id: group.company_id
            }),
        ))
        .await
}

/// A new member of `company` in these custom groups (no default ones).
async fn member_of(company: &Company, name: &str, email: &str, groups: &[&Group]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(company, &user).await?;
    for group in groups {
        add_to(group, &user).await?;
    }
    Ok(user)
}

async fn set_overrides(company: &Company, user: &User, overrides: &[(Permission, bool)]) -> laravel::Result<()> {
    let overrides: BTreeMap<Permission, bool> = overrides.iter().copied().collect();
    audit::transaction(async || access::set_overrides(company, user, &overrides).await).await
}

/// The user's limit as `po_approval_limit` reads it, checked against the bulk loader.
async fn limit_of(company: &Company, user: &User) -> laravel::Result<Option<ApprovalLimit>> {
    let one = access::po_approval_limit(user, company).await?;
    if !user.is_super_admin {
        let everyone = access::grants_by_user(company.id).await?;
        let bulk = everyone
            .get(&user.id)
            .and_then(|grants| grants.po_approval_limit().cloned());
        assert_eq!(one, bulk, "grants_by_user disagrees for {}", user.name);
    }
    Ok(one)
}

fn upto(amount: &str) -> Option<ApprovalLimit> {
    Some(ApprovalLimit::UpTo(d(amount)))
}

// ---------------------------------------------------------------------------------------------
// Approval limits
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn implied_approving_groups_count_and_the_highest_limit_wins(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[Permission::PurchaseOrdersApprove], Some("30000")).await?;
    let seniors = custom_group(&s.alpha, "Seniors", &[Permission::PurchaseOrdersApprove], Some("80000")).await?;
    let heads = custom_group(&s.alpha, "Heads", &[Permission::PurchaseOrdersApprove], None).await?;
    // No approve of its own: its big limit counts for nothing, the implied Buyers' does.
    let leads = custom_group(&s.alpha, "Leads", &[Permission::ProductsView], Some("900000")).await?;
    implies(&leads, &[&buyers]).await?;
    implies(&seniors, &[&buyers]).await?;
    implies(&heads, &[&buyers]).await?;

    let lead = member_of(&s.alpha, "Lee Lead", "lee@edges.test", &[&leads]).await?;
    assert_eq!(
        limit_of(&s.alpha, &lead).await?,
        upto("30000"),
        "through an implied group"
    );

    let senior = member_of(&s.alpha, "Sen Senior", "sen@edges.test", &[&seniors]).await?;
    assert_eq!(
        limit_of(&s.alpha, &senior).await?,
        upto("80000"),
        "an implied lower limit never lowers it"
    );

    let both = member_of(&s.alpha, "Bo Both", "bo@edges.test", &[&buyers, &leads, &seniors]).await?;
    assert_eq!(limit_of(&s.alpha, &both).await?, upto("80000"));

    let head = member_of(&s.alpha, "Hal Head", "hal@edges.test", &[&heads]).await?;
    assert_eq!(
        limit_of(&s.alpha, &head).await?,
        Some(ApprovalLimit::Unlimited),
        "an approving group without a limit gives none, whatever it implies"
    );

    // Unlimited reached only through an implied group still wins.
    let chiefs = custom_group(&s.alpha, "Chiefs", &[Permission::PurchaseOrdersApprove], Some("10")).await?;
    implies(&chiefs, &[&heads]).await?;
    let chief = member_of(&s.alpha, "Chi Chief", "chi@edges.test", &[&chiefs]).await?;
    assert_eq!(limit_of(&s.alpha, &chief).await?, Some(ApprovalLimit::Unlimited));

    // Approve without view still gives a limit here; the engine (slice 2) also asks for view.
    let nobody = member_of(&s.alpha, "No Body", "nobody@edges.test", &[]).await?;
    assert_eq!(limit_of(&s.alpha, &nobody).await?, None);

    Ok(())
}

#[laravel::test]
async fn a_zero_limit_covers_only_a_zero_total(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let zero = custom_group(&s.alpha, "Zero", &[Permission::PurchaseOrdersApprove], Some("0")).await?;
    let user = member_of(&s.alpha, "Zed Zero", "zed@edges.test", &[&zero]).await?;
    let limit = limit_of(&s.alpha, &user).await?.expect("may approve");
    assert!(limit.covers(&d("0.00")));
    assert!(!limit.covers(&d("0.01")));

    // Scales don't matter: 50000 covers 50000.00 and 49999.999 (never stored, still compared
    // exactly).
    let fifty = ApprovalLimit::UpTo(d("50000"));
    assert!(fifty.covers(&d("50000.00")));
    assert!(fifty.covers(&d("49999.999")));
    assert!(!fifty.covers(&d("50000.001")));

    Ok(())
}

#[laravel::test]
async fn a_denying_override_wins_everywhere(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let heads = custom_group(&s.alpha, "Heads", &[Permission::PurchaseOrdersApprove], None).await?;
    let denied = member_of(&s.alpha, "Den Denied", "den@edges.test", &[&heads]).await?;
    put_in_groups(&s.alpha, &denied, &["purchase_manager"]).await?;
    set_overrides(&s.alpha, &denied, &[(Permission::PurchaseOrdersApprove, false)]).await?;

    assert_eq!(limit_of(&s.alpha, &denied).await?, None);
    let grants = access::grants(s.alpha.id, denied.id).await?;
    assert!(!grants.effective().contains(&Permission::PurchaseOrdersApprove));
    assert!(!access::allows(&denied, &s.alpha, Permission::PurchaseOrdersApprove).await?);
    let names = access::effective_names(&denied, s.alpha.id).await?;
    assert!(!names.contains(&"purchase-orders:approve"));
    // Approve-own still comes from the Manager group; it means nothing without approve.
    assert!(names.contains(&"purchase-orders:approve-own"));

    Ok(())
}

#[laravel::test]
async fn a_granting_override_alone_gives_no_approving(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let granted = member_in(&s.alpha, "Gus Granted", "gus@edges.test", &["purchase_user"]).await?;
    set_overrides(&s.alpha, &granted, &[(Permission::PurchaseOrdersApprove, true)]).await?;

    assert_eq!(limit_of(&s.alpha, &granted).await?, None);
    let names = access::effective_names(&granted, s.alpha.id).await?;
    assert!(!names.contains(&"purchase-orders:approve"), "React never sees it");
    let grants = access::grants(s.alpha.id, granted.id).await?;
    assert!(!grants.effective().contains(&Permission::PurchaseOrdersApprove));

    // A grant on top of a limited group doesn't lift the group's limit.
    let buyers = custom_group(&s.alpha, "Buyers", &[Permission::PurchaseOrdersApprove], Some("30000")).await?;
    let limited = member_of(&s.alpha, "Lim Ited", "lim@edges.test", &[&buyers]).await?;
    set_overrides(&s.alpha, &limited, &[(Permission::PurchaseOrdersApprove, true)]).await?;
    assert_eq!(limit_of(&s.alpha, &limited).await?, upto("30000"));

    Ok(())
}

#[laravel::test]
async fn the_policy_agrees_that_a_granting_override_gives_no_approving(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let granted = member_in(&s.alpha, "Gus Granted", "gus@edges.test", &["purchase_user"]).await?;
    set_overrides(&s.alpha, &granted, &[(Permission::PurchaseOrdersApprove, true)]).await?;

    assert_eq!(access::po_approval_limit(&granted, &s.alpha).await?, None);
    assert!(
        !access::allows(&granted, &s.alpha, Permission::PurchaseOrdersApprove).await?,
        "a handler gating on CompanyPolicy::allows(purchase-orders:approve) would let them in"
    );

    Ok(())
}

#[laravel::test]
async fn super_admins_have_no_limit_in_any_company(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = create!(User::factory() { name: "Sue Super", email: "sue@edges.test", is_super_admin: true }).await?;
    join(&s.alpha, &admin).await?;
    // Even in a limited group, and even denied by an override.
    let buyers = custom_group(&s.alpha, "Buyers", &[Permission::PurchaseOrdersApprove], Some("10")).await?;
    add_to(&buyers, &admin).await?;
    set_overrides(&s.alpha, &admin, &[(Permission::PurchaseOrdersApprove, false)]).await?;

    assert_eq!(limit_of(&s.alpha, &admin).await?, Some(ApprovalLimit::Unlimited));
    assert_eq!(limit_of(&s.beta, &admin).await?, Some(ApprovalLimit::Unlimited));

    Ok(())
}

#[laravel::test]
async fn limits_are_per_company(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let alpha_heads = custom_group(&s.alpha, "Heads", &[Permission::PurchaseOrdersApprove], None).await?;
    let beta_buyers = custom_group(&s.beta, "Buyers", &[Permission::PurchaseOrdersApprove], Some("10000")).await?;
    let user = member_of(&s.alpha, "Pia Both", "pia@edges.test", &[&alpha_heads]).await?;
    let outsider = member_of(&s.alpha, "Out Sider", "out@edges.test", &[&alpha_heads]).await?;
    assert_eq!(limit_of(&s.beta, &outsider).await?, None, "not a member of Beta");

    join(&s.beta, &user).await?;
    add_to(&beta_buyers, &user).await?;
    assert_eq!(limit_of(&s.alpha, &user).await?, Some(ApprovalLimit::Unlimited));
    assert_eq!(limit_of(&s.beta, &user).await?, upto("10000"));

    // A Beta override doesn't reach Alpha.
    set_overrides(&s.beta, &user, &[(Permission::PurchaseOrdersApprove, false)]).await?;
    assert_eq!(
        access::grants_by_user(s.alpha.id).await?[&user.id].po_approval_limit(),
        Some(&ApprovalLimit::Unlimited)
    );
    assert_eq!(
        access::grants_by_user(s.beta.id).await?[&user.id].po_approval_limit(),
        None
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Money
// ---------------------------------------------------------------------------------------------

#[test]
fn line_totals_round_half_up_where_half_even_would_not() {
    for (quantity, price, total) in [
        ("1", "0.125", "0.13"),
        ("1", "0.345", "0.35"),
        ("1", "2.675", "2.68"),
        ("1", "1.005", "1.01"),
        ("1", "0.005", "0.01"),
        ("1", "0.0049", "0.00"),
        ("0.001", "4.9999", "0.00"),
        ("0.001", "5", "0.01"),
        ("3", "0.0035", "0.01"),
        ("7", "0.0715", "0.50"),
        ("0.5", "0.0250", "0.01"),
        ("1", "5", "5.00"),
        ("99999999999.999", "0.0001", "10000000.00"),
        ("12345678.901", "2.3456", "28958024.43"),
    ] {
        assert_eq!(
            purchasing::line_total(&d(quantity), &d(price)).to_string(),
            total,
            "{quantity} × {price}"
        );
    }
}

#[test]
fn the_total_is_the_sum_of_the_rounded_lines_not_the_rounded_sum() {
    let (one, half_cent) = (d("1"), d("0.005"));
    let totals = purchasing::totals([(&one, &half_cent), (&one, &half_cent), (&one, &half_cent)]);
    assert_eq!(totals.lines, vec![d("0.01"), d("0.01"), d("0.01")]);
    // The unrounded sum, 0.015, would round to 0.02.
    assert_eq!(totals.total.to_string(), "0.03");

    let (third, small) = (d("0.333"), d("0.0150"));
    let totals = purchasing::totals([(&third, &small); 200]);
    assert_eq!(totals.lines.len(), 200);
    assert!(totals.lines.iter().all(|line| line.to_string() == "0.00"));
    assert_eq!(totals.total.to_string(), "0.00");
    assert_eq!(totals.untaxed_total, totals.total);
}

#[laravel::test]
async fn stored_totals_keep_centavos_per_line(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let order = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&bolt, "1", "0.005"),
            po_line(&nut, "1", "0.005"),
            po_line(&washer, "1", "0.005"),
        ],
    )
    .await?;
    let stored = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(stored.total.to_string(), "0.03");
    let lines = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(order.id))
        .get()
        .await?;
    let sum = lines
        .iter()
        .fold(Decimal::default(), |sum, line| &sum + &line.line_total);
    assert_eq!(sum, stored.total);
    assert!(lines.iter().all(|line| line.line_total.to_string() == "0.01"));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Still to receive and purchased
// ---------------------------------------------------------------------------------------------

/// A product counted in a "Pack of 16" (factor 16), so 1 pcs is 0.0625 of its stock unit.
async fn packed_product(company: &Company) -> laravel::Result<(Product, Unit)> {
    let pack = create!(Unit::factory() { name: "Pack of 16", factor: Decimal::from(16) }).await?;
    let mut nut = product(company, "Hex nut M8", "NUT-M8").await?;
    audit::transaction(async || update!(nut { stock_unit_id: pack.id }).await).await?;
    Ok((nut, pack))
}

async fn set_received(order: &PurchaseOrder, received: &[&str]) -> laravel::Result<()> {
    let lines = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(order.id))
        .order_by(PurchaseOrderLine::position)
        .get()
        .await?;
    for (mut line, quantity) in lines.into_iter().zip(received) {
        audit::transaction(async || {
            update!(line {
                received_quantity: d(quantity)
            })
            .await
        })
        .await?;
    }
    Ok(())
}

#[laravel::test]
async fn still_to_receive_is_in_the_stock_unit_rounded_half_up(_app: Application) -> laravel::Result<()> {
    let Setup {
        s, acme, box_of_100, ..
    } = setup().await?;
    let (nut, _pack) = packed_product(&s.alpha).await?;

    let order = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&nut, "1", "1").in_unit(Unit::PCS)],
    )
    .await?;
    set_po_state(&order, PoState::Approved).await?;
    // 1/16 = 0.0625: half up gives 0.063 (half even would give 0.062).
    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &nut).await?.to_string(),
        "0.063"
    );
    assert_eq!(purchasing::purchased(s.alpha.id, &nut).await?.to_string(), "0.063");

    // 30 pcs and 1 Box of 100 more: (1 + 30 + 100) / 16 = 8.1875.
    let more = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&nut, "30", "1").in_unit(Unit::PCS),
            po_line(&nut, "1", "100").in_unit(box_of_100.id),
        ],
    )
    .await?;
    set_po_state(&more, PoState::Approved).await?;
    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &nut).await?.to_string(),
        "8.188"
    );

    // The box line saved when a box held 50: its own factor counts, not the unit's today.
    let mut box_line = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(more.id) & PurchaseOrderLine::unit_id.eq(box_of_100.id))
        .first_or_fail()
        .await?;
    audit::transaction(async || update!(box_line { unit_factor: d("50") }).await).await?;
    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &nut).await?.to_string(),
        "5.063"
    );
    assert_eq!(purchasing::purchased(s.alpha.id, &nut).await?.to_string(), "5.063");

    Ok(())
}

#[laravel::test]
async fn only_approved_and_partially_received_pos_are_still_to_receive(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let line = |quantity| vec![po_line(&bolt, quantity, "1")];

    // Received but short (2 of 5): closed, nothing more to come.
    let received = purchase_order(&s.alpha, &acme, &s.alpha_user, line("5")).await?;
    set_po_state(&received, PoState::Received).await?;
    set_received(&received, &["2"]).await?;
    let waiting = purchase_order(&s.alpha, &acme, &s.alpha_user, line("7")).await?;
    set_po_state(&waiting, PoState::ToApprove).await?;
    purchase_order(&s.alpha, &acme, &s.alpha_user, line("9")).await?; // a draft
    let cancelled = purchase_order(&s.alpha, &acme, &s.alpha_user, line("11")).await?;
    set_po_state(&cancelled, PoState::Approved).await?;
    set_po_state(&cancelled, PoState::Cancelled).await?;
    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &bolt).await?.to_string(),
        "0.000"
    );

    // Fully received while still partially received elsewhere: floored at 0 per line.
    let partly = purchase_order(&s.alpha, &acme, &s.alpha_user, line("4")).await?;
    set_po_state(&partly, PoState::PartiallyReceived).await?;
    set_received(&partly, &["4"]).await?;
    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &bolt).await?.to_string(),
        "0.000"
    );
    set_received(&partly, &["1.5"]).await?;
    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &bolt).await?.to_string(),
        "2.500"
    );

    // Beta's approved PO never counts in Alpha, and Alpha's never in Beta.
    let beta = purchase_order(&s.beta, &acme, &s.beta_user, line("100")).await?;
    set_po_state(&beta, PoState::Approved).await?;
    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &bolt).await?.to_string(),
        "2.500"
    );
    assert_eq!(
        purchasing::still_to_receive(s.beta.id, &bolt).await?.to_string(),
        "100.000"
    );

    // Another product's lines never count.
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &nut).await?.to_string(),
        "0.000"
    );

    Ok(())
}

#[laravel::test]
async fn purchased_counts_partially_received_but_never_waiting_or_beta(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-03-01T00:00:00Z"));
    let Setup { s, acme, bolt, .. } = setup().await?;
    let line = |quantity| vec![po_line(&bolt, quantity, "1")];

    let partly = purchase_order(&s.alpha, &acme, &s.alpha_user, line("4")).await?;
    set_po_state(&partly, PoState::PartiallyReceived).await?;
    set_received(&partly, &["1"]).await?;
    let waiting = purchase_order(&s.alpha, &acme, &s.alpha_user, line("7")).await?;
    set_po_state(&waiting, PoState::ToApprove).await?;
    let beta = purchase_order(&s.beta, &acme, &s.beta_user, line("100")).await?;
    set_po_state(&beta, PoState::Approved).await?;

    // The whole ordered quantity, whatever was received.
    assert_eq!(purchasing::purchased(s.alpha.id, &bolt).await?.to_string(), "4.000");

    // Approved, then back to draft (slice 7): no longer counts.
    let reopened = purchase_order(&s.alpha, &acme, &s.alpha_user, line("9")).await?;
    let reopened = set_po_state(&reopened, PoState::Approved).await?;
    assert_eq!(purchasing::purchased(s.alpha.id, &bolt).await?.to_string(), "13.000");
    set_po_state(&reopened, PoState::Draft).await?;
    assert_eq!(purchasing::purchased(s.alpha.id, &bolt).await?.to_string(), "4.000");

    // A day short of a year still counts; a second past it doesn't.
    app.travel_to(at("2027-02-28T00:00:00Z"));
    assert_eq!(purchasing::purchased(s.alpha.id, &bolt).await?.to_string(), "4.000");
    app.travel_to(at("2027-03-01T00:00:01Z"));
    assert_eq!(purchasing::purchased(s.alpha.id, &bolt).await?.to_string(), "0.000");

    Ok(())
}

#[laravel::test]
async fn the_product_page_shows_purchased_and_forecast_by_permission(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let stock = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock, "20", "2.5").await?;
    let order = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "5", "250").in_unit(box_of_100.id)],
    )
    .await?;
    set_po_state(&order, PoState::PartiallyReceived).await?;
    set_received(&order, &["2"]).await?;

    let summary = async |user: &User| -> Option<Value> {
        let response = app.get(format!("/alpha/products/{}", bolt.id)).acting_as(user).await;
        let page = response.assert_ok().assert_inertia();
        page.prop("stock").cloned()
    };

    // Inventory: on hand and forecast (20 + 300 still to come), and purchased too since Inventory:
    // User views POs (Sprint 15).
    let stocker = member_in(&s.alpha, "Ivy Inventory", "ivy@edges.test", &["inventory_user"]).await?;
    let shown = summary(&stocker).await.expect("a summary");
    assert_eq!(shown["onHand"], "20.000");
    assert_eq!(shown["forecast"], "320.000");
    assert_eq!(shown["purchased"], "500.000");

    // Stock without purchase-orders:view: no purchased.
    let blind = member_in(&s.alpha, "Ivo Blind", "ivo@edges.test", &["inventory_user"]).await?;
    audit::transaction(async || {
        create!(app::models::PermissionOverride {
            company_id: s.alpha.id,
            user_id: blind.id,
            permission: Permission::PurchaseOrdersView.name(),
            granted: false,
        })
        .await
    })
    .await?;
    let shown = summary(&blind).await.expect("a summary");
    assert_eq!(shown["onHand"], "20.000");
    assert!(shown.get("purchased").is_none(), "{shown}");

    // Purchase only: purchased, nothing about stock.
    let buyer = member_in(&s.alpha, "Bea Buyer", "bea@edges.test", &["purchase_user"]).await?;
    let shown = summary(&buyer).await.expect("a summary");
    assert_eq!(shown["purchased"], "500.000");
    assert!(shown.get("onHand").is_none(), "{shown}");
    assert!(shown.get("forecast").is_none(), "{shown}");

    // Neither: no summary at all.
    let catalog = member_in(&s.alpha, "Sal Sales", "sal@edges.test", &["sales_own"]).await?;
    assert_eq!(summary(&catalog).await, None);

    // A Service on a PO line shows none, whoever looks.
    let mut service = product(&s.alpha, "Installation", "SVC-1").await?;
    audit::transaction(async || {
        update!(service {
            product_type: ProductType::Service
        })
        .await
    })
    .await?;
    let ordered = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&service, "1", "500")]).await?;
    set_po_state(&ordered, PoState::Approved).await?;
    let viewer = member_in(&s.alpha, "Vi Viewer", "vi@edges.test", &["viewer"]).await?;
    let response = app
        .get(format!("/alpha/products/{}", service.id))
        .acting_as(&viewer)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert!(page.prop("stock").is_none_or(Value::is_null));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Used by
// ---------------------------------------------------------------------------------------------

fn names(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|company| company["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[laravel::test]
async fn used_by_lists_each_active_other_company_once(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let mut gamma = gamma().await?;
    let other = supplier(&s.alpha, "Other Supply").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let viewer = member_in(&s.alpha, "Vi Viewer", "vi@edges.test", &["viewer"]).await?;
    let beta_viewer = member_in(&s.beta, "Be Viewer", "bevi@edges.test", &["viewer"]).await?;

    // Beta: settings for the bolt and a cancelled PO for it from Acme; listed once.
    audit::transaction(async || {
        create!(CompanyProduct {
            company_id: s.beta.id,
            product_id: bolt.id,
            unit_category_id: bolt.unit_category_id,
        })
        .await
    })
    .await?;
    let beta = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "2")]).await?;
    set_po_state(&beta, PoState::Cancelled).await?;
    purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "2", "2")]).await?;
    // Gamma ordered both, but is no longer active.
    purchase_order(&gamma, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    audit::transaction(async || update!(gamma { is_active: false }).await).await?;
    // Alpha's own PO, for the nut from another supplier.
    purchase_order(&s.alpha, &other, &s.alpha_user, vec![po_line(&nut, "1", "2")]).await?;

    let used_by = async |user: &User, url: String, path: &str| -> Vec<String> {
        let response = app.get(url).acting_as(user).await;
        let page = response.assert_ok().assert_inertia();
        names(page.prop(path))
    };
    assert_eq!(
        used_by(&viewer, format!("/alpha/products/{}", bolt.id), "product.usedBy").await,
        ["Beta"]
    );
    assert_eq!(
        used_by(&viewer, format!("/alpha/contacts/{}", acme.id), "partner.usedBy").await,
        ["Beta"]
    );
    // The nut and the other supplier: only Alpha orders them, so nobody else uses them here.
    assert!(
        used_by(&viewer, format!("/alpha/products/{}", nut.id), "product.usedBy")
            .await
            .is_empty()
    );
    assert!(
        used_by(&viewer, format!("/alpha/contacts/{}", other.id), "partner.usedBy")
            .await
            .is_empty()
    );
    // Seen from Beta, Alpha uses the nut and the other supplier.
    assert_eq!(
        used_by(&beta_viewer, format!("/beta/products/{}", nut.id), "product.usedBy").await,
        ["Alpha"]
    );
    assert_eq!(
        used_by(&beta_viewer, format!("/beta/contacts/{}", other.id), "partner.usedBy").await,
        ["Alpha"]
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The type and stock unit guard, and units in use
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_stock_unit_guard_names_its_reason(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let editor = manager_of(&s.alpha, "Ed Editor", "ed@edges.test").await?;
    // Only a cancelled PO line, in another company: still locked.
    let beta = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "2")]).await?;
    set_po_state(&beta, PoState::Cancelled).await?;

    let errors = async |changes: Value| -> Value {
        let response = app
            .put(format!("/alpha/products/{}", bolt.id))
            .acting_as(&editor)
            .json(edit_form(&bolt, changes))
            .await;
        response.assert_status(422);
        response.json()["errors"].clone()
    };
    let shown = errors(json!({ "stock_unit_id": box_of_100.id, "purchase_unit_id": box_of_100.id })).await;
    assert_eq!(
        shown["stock_unit_id"][0],
        "The stock unit can't change once the product is on a purchase order."
    );
    // Both at once: both errors, and the name typed beside them isn't saved.
    let shown = errors(json!({ "product_type": "service", "stock_unit_id": box_of_100.id, "name": "Renamed" })).await;
    assert!(
        shown.get("product_type").is_some() && shown.get("stock_unit_id").is_some(),
        "{shown}"
    );
    let stored = Product::find_or_fail(bolt.id).await?;
    assert_eq!((stored.name.as_str(), stored.stock_unit_id), ("Hex bolt M8", Unit::PCS));

    // With stock moves too, the stock moves are named first.
    let stock = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock, "1", "1").await?;
    let shown = errors(json!({ "product_type": "service" })).await;
    assert_eq!(
        shown["product_type"][0],
        "The type can't change once the product has stock moves."
    );

    Ok(())
}

#[laravel::test]
async fn a_service_on_a_po_line_stays_a_service(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, .. } = setup().await?;
    let editor = manager_of(&s.alpha, "Ed Editor", "ed@edges.test").await?;
    let mut service = product(&s.alpha, "Installation", "SVC-1").await?;
    audit::transaction(async || {
        update!(service {
            product_type: ProductType::Service
        })
        .await
    })
    .await?;
    purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&service, "1", "500")]).await?;

    app.put(format!("/alpha/products/{}", service.id))
        .acting_as(&editor)
        .json(edit_form(&service, json!({ "product_type": "stocked" })))
        .await
        .assert_invalid(&["product_type"]);
    assert_eq!(
        Product::find_or_fail(service.id).await?.product_type,
        ProductType::Service
    );

    Ok(())
}

#[laravel::test]
async fn a_unit_on_a_po_line_or_supplier_price_keeps_its_factor(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let admin = manager_of(&s.alpha, "Ada Admin", "ada@edges.test").await?;
    let on_line = create!(Unit::factory() { name: "Box of 12", factor: Decimal::from(12) }).await?;
    let on_price = create!(Unit::factory() { name: "Box of 24", factor: Decimal::from(24) }).await?;
    purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "1", "30").in_unit(on_line.id)],
    )
    .await?;
    let mut price = supplier_price(&s.alpha, &acme, &bolt, "60", "PHP").await?;
    audit::transaction(async || update!(price { unit_id: on_price.id }).await).await?;

    for unit in [&on_line, &on_price] {
        app.put(format!("/alpha/units/{}", unit.id))
            .acting_as(&admin)
            .json(json!({ "name": unit.name, "unit_category_id": unit.unit_category_id, "factor": "6" }))
            .await
            .assert_invalid(&["factor"]);
        app.put(format!("/alpha/units/{}", unit.id))
            .acting_as(&admin)
            .json(json!({ "name": unit.name, "unit_category_id": app::models::UnitCategory::WEIGHT, "factor": unit.factor.to_string() }))
            .await
            .assert_invalid(&["factor"]);
        app.delete(format!("/alpha/units/{}", unit.id))
            .acting_as(&admin)
            .json(json!({}))
            .await
            .assert_invalid(&["unit"]);
        assert_eq!(Unit::find_or_fail(unit.id).await?.factor, unit.factor);
    }
    // Renaming is fine.
    app.put(format!("/alpha/units/{}", on_line.id))
        .acting_as(&admin)
        .json(json!({ "name": "Dozen box", "unit_category_id": on_line.unit_category_id, "factor": "12" }))
        .await
        .assert_redirect();
    assert_eq!(Unit::find_or_fail(on_line.id).await?.name, "Dozen box");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The Audit log for each combination of purchase-orders:view and suppliers:view
// ---------------------------------------------------------------------------------------------

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

fn record_types_of(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| row["recordType"].as_str().map(str::to_owned))
        .collect()
}

fn filters(value: Value) -> AuditFilters {
    serde_json::from_value(value).expect("filters")
}

struct Seen {
    record_types: Vec<String>,
    events: Vec<String>,
    record_type_options: Vec<String>,
    actors: Vec<String>,
    export: String,
}

async fn audit_as(app: &Application, user: &User, company: &Company) -> laravel::Result<Seen> {
    let response = app
        .get(format!("/{}/settings/audit", company.code))
        .acting_as(user)
        .await;
    let page = response.assert_ok().assert_inertia();
    let rows = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows");
    let actors = page
        .prop("users")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|option| option["label"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let visible = Visible::to(user, company).await?;
    let sheet = audit_exports::sheet(company, &filters(json!({})), visible).await?;
    Ok(Seen {
        record_types: record_types_of(&rows),
        events: strings(page.prop("events")),
        record_type_options: strings(page.prop("recordTypes")),
        actors,
        export: format!("{:?}", sheet.rows),
    })
}

#[laravel::test]
async fn the_audit_log_hides_pos_and_supplier_prices_for_each_permission_combination(
    app: Application,
) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let admin = access::ADMINISTRATOR;
    let neither = member_in(&s.alpha, "Nei Ther", "neither@edges.test", &[admin]).await?;
    let orders_only = member_in(&s.alpha, "Ord Only", "orders@edges.test", &[admin, "purchase_user"]).await?;
    set_overrides(&s.alpha, &orders_only, &[(Permission::SuppliersView, false)]).await?;
    let prices_only = member_in(&s.alpha, "Pri Only", "prices@edges.test", &[admin, "purchase_user"]).await?;
    set_overrides(&s.alpha, &prices_only, &[(Permission::PurchaseOrdersView, false)]).await?;
    let both = member_in(&s.alpha, "Bot Both", "both@edges.test", &[admin, "purchase_user"]).await?;
    let root = create!(User::factory() { name: "Sue Super", email: "sue@edges.test", is_super_admin: true }).await?;
    join(&s.alpha, &root).await?;
    // Actors whose only entries in Alpha's log are of one kind.
    let pat = create!(User::factory() { name: "Pat Orders", email: "pat@edges.test" }).await?;
    let sam = create!(User::factory() { name: "Sam Prices", email: "sam@edges.test" }).await?;
    let cat = create!(User::factory() { name: "Cat Catalog", email: "cat@edges.test" }).await?;

    audit::act_as(&pat);
    let order = purchase_order(&s.alpha, &acme, &pat, vec![po_line(&bolt, "1", "2")]).await?;
    let order = set_po_state(&order, PoState::ToApprove).await?;
    set_po_state(&order, PoState::Approved).await?;
    audit::act_as(&sam);
    let mut price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    audit::transaction(async || update!(price { price: d("13") }).await).await?;
    audit::act_as(&cat);
    product(&s.alpha, "Hex nut M8", "NUT-M8").await?;

    let po_types = ["purchase_order".to_owned(), "purchase_order_line".to_owned()];
    let price_type = "supplier_price".to_owned();
    for (user, sees_orders, sees_prices) in [
        (&neither, false, false),
        (&orders_only, true, false),
        (&prices_only, false, true),
        (&both, true, true),
        (&root, true, true),
    ] {
        let seen = audit_as(&app, user, &s.alpha).await?;
        let who = &user.name;
        for kind in &po_types {
            assert_eq!(seen.record_types.contains(kind), sees_orders, "{who}: rows {kind}");
            assert_eq!(
                seen.record_type_options.contains(kind),
                sees_orders,
                "{who}: filter {kind}"
            );
        }
        assert_eq!(seen.record_types.contains(&price_type), sees_prices, "{who}: rows");
        assert_eq!(
            seen.record_type_options.contains(&price_type),
            sees_prices,
            "{who}: filter"
        );
        assert_eq!(
            seen.events.iter().any(|event| event.starts_with("po.")),
            sees_orders,
            "{who}: events"
        );
        assert_eq!(
            seen.actors.contains(&"Pat Orders".to_owned()),
            sees_orders,
            "{who}: actors"
        );
        assert_eq!(
            seen.actors.contains(&"Sam Prices".to_owned()),
            sees_prices,
            "{who}: actors"
        );
        assert!(seen.actors.contains(&"Cat Catalog".to_owned()), "{who}: actors");
        assert_eq!(seen.export.contains("Purchase order"), sees_orders, "{who}: export");
        assert_eq!(seen.export.contains("Supplier price"), sees_prices, "{who}: export");
        assert!(seen.export.contains("Hex nut M8"), "{who}: export");
    }

    // Asking for them by filter gets nothing either.
    for url in [
        "/alpha/settings/audit?event=po.approved".to_owned(),
        format!("/alpha/settings/audit?user={}", pat.id),
        "/alpha/settings/audit?record_type=purchase_order".to_owned(),
    ] {
        let response = app.get(&url).acting_as(&prices_only).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(
            page.prop("entries.data").and_then(Value::as_array).map(Vec::len),
            Some(0),
            "{url}"
        );
    }
    let response = app
        .get(format!("/alpha/settings/audit?user={}", sam.id))
        .acting_as(&orders_only)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("entries.data").and_then(Value::as_array).map(Vec::len),
        Some(0)
    );
    let visible = Visible::to(&orders_only, &s.alpha).await?;
    let sheet = audit_exports::sheet(&s.alpha, &filters(json!({ "record_type": "supplier_price" })), visible).await?;
    assert!(sheet.rows.is_empty());
    let visible = Visible::to(&prices_only, &s.alpha).await?;
    let sheet = audit_exports::sheet(&s.alpha, &filters(json!({ "event": "po.approved" })), visible).await?;
    assert!(sheet.rows.is_empty());

    // Beta's own Audit log never shows Alpha's PO, whoever looks.
    let beta_both = member_in(&s.beta, "Bet Both", "betboth@edges.test", &[admin, "purchase_user"]).await?;
    let seen = audit_as(&app, &beta_both, &s.beta).await?;
    assert!(
        !seen.record_types.iter().any(|kind| po_types.contains(kind)),
        "{:?}",
        seen.record_types
    );
    assert!(!seen.actors.contains(&"Pat Orders".to_owned()));

    Ok(())
}

#[laravel::test]
async fn the_product_history_hides_supplier_prices_without_suppliers_view(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let mut price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    audit::transaction(async || update!(price { price: d("13") }).await).await?;
    let price_id = price.id;
    audit::transaction(async || price.delete().await).await?;
    let logged = crate::support::entries(SupplierPrice::RECORD_TYPE, price_id).await?;
    assert_eq!(logged.len(), 3, "created, updated, deleted");

    let count = |history: Vec<Value>| {
        record_types_of(&history)
            .iter()
            .filter(|kind| *kind == "supplier_price")
            .count()
    };
    let url = format!("/alpha/products/{}", bolt.id);
    let stocker = member_in(&s.alpha, "Ivy Inventory", "ivy@edges.test", &["inventory_manager"]).await?;
    assert_eq!(count(page_history(&app, &stocker, url.clone()).await), 0);
    let buyer = member_in(&s.alpha, "Bea Buyer", "bea@edges.test", &["purchase_user"]).await?;
    assert_eq!(count(page_history(&app, &buyer, url.clone()).await), 3);
    let denied = member_in(&s.alpha, "Den Denied", "den@edges.test", &["purchase_user"]).await?;
    set_overrides(&s.alpha, &denied, &[(Permission::SuppliersView, false)]).await?;
    assert_eq!(count(page_history(&app, &denied, url.clone()).await), 0);
    let root = create!(User::factory() { name: "Sue Super", email: "sue@edges.test", is_super_admin: true }).await?;
    join(&s.alpha, &root).await?;
    assert_eq!(count(page_history(&app, &root, url).await), 3);

    // The supplierPrices prop follows the same permission.
    let response = app
        .get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&stocker)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert!(page.prop("supplierPrices").is_none());

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Purchase orders as records, from another company
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn another_companys_po_is_not_found_for_notes_checks_and_viewers(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["purchase_manager"]).await?;
    let beta_colleague = member_in(&s.beta, "Bo Beta", "bo@edges.test", &["purchase_manager"]).await?;
    let root = create!(User::factory() { name: "Sue Super", email: "sue@edges.test", is_super_admin: true }).await?;
    join(&s.beta, &root).await?;

    for user in [&s.beta_user, &root] {
        app.get(format!("/beta/record-viewers?type=purchase_order&id={}", order.id))
            .acting_as(user)
            .await
            .assert_not_found();
        app.post("/beta/check-requests")
            .acting_as(user)
            .json(json!({ "type": "purchase_order", "id": order.id, "user_id": beta_colleague.id }))
            .await
            .assert_not_found();
        app.post("/beta/notes")
            .acting_as(user)
            .json(json!({ "type": "purchase_order", "id": order.id, "body": "Hello" }))
            .await
            .assert_not_found();
    }
    assert_eq!(app::models::Note::query().count().await?, 0);
    assert_eq!(app::models::Notification::query().count().await?, 0);

    // In its own company, the viewers are those with purchase-orders:view.
    let buyer = member_in(&s.alpha, "Bea Buyer", "bea@edges.test", &["purchase_user"]).await?;
    let response = app
        .get(format!("/alpha/record-viewers?type=purchase_order&id={}", order.id))
        .acting_as(&buyer)
        .await;
    response.assert_ok();
    let viewers: Vec<String> = response
        .json()
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|viewer| viewer["name"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(viewers, ["Bea Buyer"]);

    Ok(())
}

#[laravel::test]
async fn a_notification_pointing_at_another_companys_po_is_redacted(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let beta_order = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "2")]).await?;
    let alpha_order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    let buyer = member_in(&s.alpha, "Bea Buyer", "bea@edges.test", &["purchase_manager"]).await?;
    // Same company id prefix in both: Beta's PO is also PO2600001.
    let data = |order: &PurchaseOrder| NotificationData {
        number: Some(order.number.clone()),
        amount: Some("2.00".into()),
        ..Default::default()
    };
    let send = async |order: &PurchaseOrder| {
        notifications::send(
            Some(&s.alpha_user),
            buyer.id,
            &s.alpha,
            NotificationKind::ApprovalRequested,
            &Target::PurchaseOrder(order.clone()),
            data(order),
        )
        .await
    };
    let own = send(&alpha_order).await?;
    let crossed = send(&beta_order).await?;

    let lines = notifications::lines(&buyer, vec![own, crossed]).await?;
    let own = serde_json::to_value(&lines[0])?;
    assert_eq!(own["label"], Value::String(alpha_order.number.clone()));
    assert_eq!(own["data"]["amount"], "2.00");
    let crossed = serde_json::to_value(&lines[1])?;
    assert_eq!(crossed["label"], Value::Null, "{crossed}");
    assert_eq!(crossed["data"], json!({}));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Composite keys and database checks
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn composite_keys_hold_units_to_the_products_category(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    let mass = app::models::UnitCategory::WEIGHT;

    // A line claiming the bolt is in the mass category, with kilograms.
    let line = async |unit_category_id: i64, unit_id: i64, purchase_order_id: i64| {
        audit::transaction(async || {
            create!(PurchaseOrderLine {
                company_id: s.alpha.id,
                purchase_order_id: purchase_order_id,
                position: 1,
                product_id: bolt.id,
                unit_category_id: unit_category_id,
                description: "Hex bolt M8",
                quantity: d("1"),
                unit_id: unit_id,
                unit_factor: d("1"),
                unit_price: d("1"),
                line_total: d("1"),
            })
            .await
        })
        .await
    };
    assert!(key_violation(line(mass, Unit::KG, order.id).await));
    assert!(key_violation(line(bolt.unit_category_id, Unit::KG, order.id).await));
    assert!(key_violation(
        line(bolt.unit_category_id, Unit::PCS, order.id + 1000).await
    ));
    line(bolt.unit_category_id, Unit::PCS, order.id).await?;

    let price = async |unit_category_id: i64, unit_id: i64| {
        audit::transaction(async || {
            create!(SupplierPrice {
                supplier_id: acme.id,
                product_id: bolt.id,
                unit_category_id: unit_category_id,
                owner_company_id: s.alpha.id,
                unit_id: unit_id,
                price: d("1"),
                currency: "PHP",
            })
            .await
        })
        .await
    };
    assert!(key_violation(price(mass, Unit::KG).await));
    assert!(key_violation(price(bolt.unit_category_id, Unit::KG).await));
    price(bolt.unit_category_id, Unit::PCS).await?;

    // An Alpha approval can't be pointed at from a Beta PO either way round.
    let beta_order = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "2")]).await?;
    let alpha_approval = audit::transaction(async || {
        create!(Approval {
            company_id: s.alpha.id,
            record_type: RecordType::PurchaseOrder,
            record_id: order.id,
            reasons: Json(Vec::new()),
            amount: d("2"),
            requested_by: Some(s.alpha_user.id),
            requested_at: laravel::now().timestamp(),
        })
        .await
    })
    .await?;
    let mut crossed = beta_order.clone();
    let pointed = audit::transaction(async || {
        update!(crossed {
            approval_id: Some(alpha_approval.id)
        })
        .await
    })
    .await;
    assert!(key_violation(pointed));

    Ok(())
}

#[laravel::test]
async fn database_checks_on_limits_approvals_orders_and_notifications(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;

    let limit = async |amount: &str| custom_group(&s.alpha, &format!("Limit {amount}"), &[], Some(amount)).await;
    assert!(check_violation(limit("-0.01").await));
    limit("0").await?;

    let approval = async |amount: &str, state: ApprovalState, decided: bool| {
        audit::transaction(async || {
            create!(Approval {
                company_id: s.alpha.id,
                record_type: RecordType::PurchaseOrder,
                record_id: order.id,
                reasons: Json(Vec::new()),
                amount: d(amount),
                requested_by: Some(s.alpha_user.id),
                requested_at: laravel::now().timestamp(),
                state: state,
                decided_at: decided.then(|| laravel::now().timestamp()),
            })
            .await
        })
        .await
    };
    assert!(check_violation(approval("-1", ApprovalState::Open, false).await));
    assert!(
        check_violation(approval("1", ApprovalState::Open, true).await),
        "open with a decision time"
    );
    assert!(
        check_violation(approval("1", ApprovalState::Approved, false).await),
        "approved without one"
    );
    approval("1", ApprovalState::Approved, true).await?;
    // Closed ones don't count against the one open request.
    approval("1", ApprovalState::Withdrawn, true).await?;
    approval("0", ApprovalState::Open, false).await?;

    let totals = async |total: &str| {
        let mut order = order.clone();
        audit::transaction(async || update!(order { total: d(total) }).await).await
    };
    assert!(check_violation(totals("-0.01").await));
    let untaxed = async |total: &str| {
        let mut order = order.clone();
        audit::transaction(async || {
            update!(order {
                untaxed_total: d(total)
            })
            .await
        })
        .await
    };
    assert!(check_violation(untaxed("-0.01").await));

    let position = async |position: i32| {
        let mut line = PurchaseOrderLine::query()
            .filter(PurchaseOrderLine::purchase_order_id.eq(order.id))
            .first_or_fail()
            .await?;
        audit::transaction(async || update!(line { position: position }).await).await
    };
    assert!(check_violation(position(-1).await));
    let line_total = async |total: &str| {
        let mut line = PurchaseOrderLine::query()
            .filter(PurchaseOrderLine::purchase_order_id.eq(order.id))
            .first_or_fail()
            .await?;
        audit::transaction(async || update!(line { line_total: d(total) }).await).await
    };
    assert!(check_violation(line_total("-0.01").await));

    // The new notification kinds are allowed, anything else isn't.
    notifications::send(
        Some(&s.alpha_user),
        s.alpha_user.id,
        &s.alpha,
        NotificationKind::ApprovalDecided,
        &Target::PurchaseOrder(order.clone()),
        NotificationData::default(),
    )
    .await?;
    let alpha_id = s.alpha.id;
    let user_id = s.alpha_user.id;
    let order_id = order.id;
    let bogus = db::transaction(async |_| {
        db::query!(
            "INSERT INTO notifications (user_id, company_id, kind, actor_name, record_type, record_id, data, created_at) \
             VALUES ({user_id}, {alpha_id}, 'approval_bogus', 'x', 'purchase_order', {order_id}, jsonb_build_object(), now())"
        )
        .statement()
        .await
    })
    .await;
    assert!(check_violation(bogus));

    Ok(())
}
