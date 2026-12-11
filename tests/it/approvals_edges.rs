//! Sprint 14 slice 2, the approvals engine, tried from the edges (tester): limit boundaries in
//! every list, implied groups, deny overrides, one user in two companies, who the eligible list
//! and Waiting for me never hold, chosen approvers, steps on a request that is no longer open,
//! tampered totals, redaction for an approver who lost access, one history entry per step and
//! nothing written by a refused step, the approvers JSON (isolation, permissions, throttle), and a
//! PO without lines. The PO approval routes come in slice 7; these call `approvals::*` directly.

use crate::support::{
    TwoCompanies, entries, group, join, member_in, notifications_of, po_line, product, purchase_order, put_in_groups,
    set_approval_limit, set_po_state, supplier, two_companies, use_currency,
};
use app::access::{self, Permission};
use app::approvals::{self, Request, Submitted};
use app::audit;
use app::models::{
    Approval, ApprovalState, AuditLog, Company, Group, Notification, NotificationKind, Partner, PermissionOverride,
    PoState, Product, PurchaseOrder, PurchaseOrderLine, User,
};
use app::notifications;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

fn refusal<T: std::fmt::Debug>(result: laravel::Result<T>) -> (String, String) {
    let error = result.expect_err("refused");
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("not a validation error: {error}"));
    let (field, messages) = invalid.errors().first().expect("an error");
    (field.clone(), messages[0].clone())
}

fn status<T: std::fmt::Debug>(result: laravel::Result<T>) -> u16 {
    result.expect_err("refused").status().as_u16()
}

/// Alpha: Purchase: User approves up to 50,000.00 (dana), Purchase: Manager has no limit and
/// approve-own (ana), Purchase: User "Rey Quest" (50,000.00) who asks for approvals. Acme Supply
/// and a Hex bolt M8.
struct World {
    s: TwoCompanies,
    ana: User,
    dana: User,
    rey: User,
    acme: Partner,
    bolt: Product,
}

async fn world() -> laravel::Result<World> {
    let s = two_companies().await?;
    give_approve(&s.alpha, "purchase_user").await?;
    set_approval_limit(&s.alpha, "purchase_user", Some("50000")).await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@edges.test", &["purchase_manager"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &["purchase_user"]).await?;
    let rey = member_in(&s.alpha, "Rey Quest", "rey@edges.test", &["purchase_user"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    Ok(World {
        s,
        ana,
        dana,
        rey,
        acme,
        bolt,
    })
}

/// Adds `purchase-orders:approve` to the company's default group with this key.
async fn give_approve(company: &Company, key: &str) -> laravel::Result<Group> {
    let target = group(company, key).await?;
    let mut permissions: Vec<Permission> = access::permissions_given_by(company.id, &[target.id])
        .await?
        .into_iter()
        .collect();
    permissions.push(Permission::PurchaseOrdersApprove);
    audit::transaction(async || access::set_group_permissions(&target, &permissions).await).await?;
    Ok(target)
}

async fn custom_group(
    company: &Company,
    name: &str,
    permissions: &[Permission],
    limit: Option<&str>,
    implies: &[i64],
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
        if !implies.is_empty() {
            access::set_group_implies(&group, implies).await?;
        }
        Ok(group)
    })
    .await
}

async fn member_of(group: &Group, company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    let user = member_in(company, name, email, &[]).await?;
    audit::transaction(async || access::add_to_group(group, &user).await).await?;
    Ok(user)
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

async fn order(w: &World, company: &Company, by: &User, total: &str) -> PurchaseOrder {
    purchase_order(company, &w.acme, by, vec![po_line(&w.bolt, "1", total)])
        .await
        .expect("a PO")
}

async fn reload(order: &PurchaseOrder) -> PurchaseOrder {
    PurchaseOrder::find_or_fail(order.id).await.expect("the PO")
}

async fn approval_of(order: &PurchaseOrder) -> Approval {
    Approval::find_or_fail(reload(order).await.approval_id.expect("an approval"))
        .await
        .expect("the approval")
}

async fn submit(user: &User, company: &Company, order: &PurchaseOrder) -> laravel::Result<Submitted> {
    approvals::submit::<PurchaseOrder>(user, company, order.id, Request::default()).await
}

fn requested(submitted: Submitted) -> (Vec<String>, Option<String>) {
    match submitted {
        Submitted::Requested { notified, nobody } => (notified, nobody),
        Submitted::Approved => panic!("approved at once, expected a request"),
    }
}

async fn eligible_names(company: &Company, order: &PurchaseOrder, requester: Option<i64>) -> Vec<String> {
    let order = reload(order).await;
    let amount = approvals_amount(&order).await;
    approvals::eligible_approvers(company, &order, &amount, requester)
        .await
        .expect("eligible")
        .into_iter()
        .map(|user| user.name)
        .collect()
}

async fn approvals_amount(order: &PurchaseOrder) -> Decimal {
    use app::approvals::Approvable;
    order.amount().await.expect("an amount")
}

async fn waiting(user: &User, company: &Company) -> Vec<i64> {
    let condition = approvals::waiting_for::<PurchaseOrder>(user, company)
        .await
        .expect("a condition");
    PurchaseOrder::query()
        .filter(condition)
        .order_by(PurchaseOrder::id)
        .pluck(PurchaseOrder::id)
        .await
        .expect("ids")
}

async fn requests_for(user: &User) -> Vec<Notification> {
    notifications_of(user)
        .await
        .expect("notifications")
        .into_iter()
        .filter(|n| n.kind == NotificationKind::ApprovalRequested)
        .collect()
}

/// Rows a step may write: approvals, notifications and audit entries, to prove a refused step
/// wrote none.
async fn written() -> (u64, u64, u64) {
    (
        Approval::query().count().await.expect("approvals"),
        Notification::query().count().await.expect("notifications"),
        AuditLog::query().count().await.expect("entries"),
    )
}

// ---------------------------------------------------------------------------------------------
// Limits
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn exactly_the_limit_counts_in_the_eligible_list_and_waiting_for_me(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // Ana's own POs, so Rey asks and Dana decides.
    let exactly = order(&w, &w.s.alpha, &w.ana, "50000.00").await;
    let over = order(&w, &w.s.alpha, &w.ana, "50000.01").await;
    let three = purchase_order(
        &w.s.alpha,
        &w.acme,
        &w.ana,
        vec![
            po_line(&w.bolt, "3", "5555.5567"), // 16,666.67 (16,666.6701)
            po_line(&w.bolt, "3", "5555.5567"),
            po_line(&w.bolt, "2", "8333.33"), // 16,666.66
        ],
    )
    .await?;
    assert_eq!(approvals_amount(&three).await, d("50000.00"));
    let rey_limit_names = |names: Vec<String>| names.contains(&"Dana Lim".to_owned());

    assert!(rey_limit_names(
        eligible_names(&w.s.alpha, &exactly, Some(w.rey.id)).await
    ));
    assert!(rey_limit_names(
        eligible_names(&w.s.alpha, &three, Some(w.rey.id)).await
    ));
    assert!(!rey_limit_names(
        eligible_names(&w.s.alpha, &over, Some(w.rey.id)).await
    ));

    // Rey's own limit covers 50,000.00 and he didn't create them: he approves at once.
    assert!(matches!(
        submit(&w.rey, &w.s.alpha, &exactly).await?,
        Submitted::Approved
    ));
    assert!(matches!(submit(&w.rey, &w.s.alpha, &three).await?, Submitted::Approved));
    requested(submit(&w.rey, &w.s.alpha, &over).await?);

    // 50,000.01 waits: not for Dana (over), but for Ana.
    assert!(waiting(&w.dana, &w.s.alpha).await.is_empty());
    assert_eq!(waiting(&w.ana, &w.s.alpha).await, vec![over.id]);
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&w.dana, &w.s.alpha, over.id, None).await),
        403
    );
    Ok(())
}

#[laravel::test]
async fn an_implied_group_gives_its_limit(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let users = group(&w.s.alpha, "purchase_user").await?;
    // Seniors hold view only but include Purchase: User (approve, 50,000.00).
    let seniors = custom_group(
        &w.s.alpha,
        "Senior buyers",
        &[Permission::PurchaseOrdersView],
        None,
        &[users.id],
    )
    .await?;
    let senior = member_of(&seniors, &w.s.alpha, "Sen Ior", "senior@edges.test").await?;
    // Leads include a 200,000.00 approving group, and are in Purchase: User too.
    let big = custom_group(
        &w.s.alpha,
        "Big approvers",
        &[Permission::PurchaseOrdersView, Permission::PurchaseOrdersApprove],
        Some("200000"),
        &[],
    )
    .await?;
    let leads = custom_group(&w.s.alpha, "Leads", &[Permission::PurchaseOrdersView], None, &[big.id]).await?;
    let lead = member_of(&leads, &w.s.alpha, "Le Ad", "lead@edges.test").await?;
    audit::transaction(async || access::add_to_group(&users, &lead).await).await?;

    assert_eq!(
        access::po_approval_limit(&senior, &w.s.alpha).await?,
        Some(access::ApprovalLimit::UpTo(d("50000")))
    );
    assert_eq!(
        access::po_approval_limit(&lead, &w.s.alpha).await?,
        Some(access::ApprovalLimit::UpTo(d("200000")))
    );

    let fifty = order(&w, &w.s.alpha, &w.ana, "50000").await;
    let more = order(&w, &w.s.alpha, &w.ana, "50000.01").await;
    let big_one = order(&w, &w.s.alpha, &w.ana, "200000").await;
    assert!(matches!(
        submit(&senior, &w.s.alpha, &fifty).await?,
        Submitted::Approved
    ));
    requested(submit(&senior, &w.s.alpha, &more).await?);
    approvals::approve::<PurchaseOrder>(&lead, &w.s.alpha, more.id, None).await?;
    assert!(matches!(
        submit(&lead, &w.s.alpha, &big_one).await?,
        Submitted::Approved
    ));
    Ok(())
}

#[laravel::test]
async fn a_deny_override_keeps_an_approver_off_every_list(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let boss = member_in(&w.s.alpha, "Bo Ss", "boss@edges.test", &["purchase_manager"]).await?;
    deny(&w.s.alpha, &boss, Permission::PurchaseOrdersApprove).await?;

    let order = order(&w, &w.s.alpha, &w.rey, "75000").await;
    let (notified, _) = requested(submit(&w.rey, &w.s.alpha, &order).await?);
    assert_eq!(notified, vec!["Ana Reyes".to_owned()]);
    assert!(requests_for(&boss).await.is_empty());
    assert!(waiting(&boss, &w.s.alpha).await.is_empty());
    let bar = approvals::bar(&boss, &w.s.alpha, &reload(&order).await).await?;
    assert!(!bar.can_decide);
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&boss, &w.s.alpha, order.id, None).await),
        403
    );
    assert_eq!(
        status(approvals::refuse::<PurchaseOrder>(&boss, &w.s.alpha, order.id, None, "No").await),
        403
    );
    // Picking them is refused too.
    let other = order_again(&w, &w.rey, "75000").await;
    let (field, _) = refusal(
        approvals::submit::<PurchaseOrder>(
            &w.rey,
            &w.s.alpha,
            other.id,
            Request {
                note: None,
                approver_id: Some(boss.id),
                ..Request::default()
            },
        )
        .await,
    );
    assert_eq!(field, "approver_id");
    Ok(())
}

async fn order_again(w: &World, by: &User, total: &str) -> PurchaseOrder {
    order(w, &w.s.alpha, by, total).await
}

#[laravel::test]
async fn an_alpha_limit_never_applies_in_beta(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // Beta's Purchase: User approves up to 1,000.00; dana is one there too.
    give_approve(&w.s.beta, "purchase_user").await?;
    set_approval_limit(&w.s.beta, "purchase_user", Some("1000")).await?;
    join(&w.s.beta, &w.dana).await?;
    put_in_groups(&w.s.beta, &w.dana, &["purchase_user"]).await?;
    let beta_buyer = member_in(&w.s.beta, "Bu Yer", "buyer@edges.test", &["purchase_user"]).await?;

    assert_eq!(
        access::po_approval_limit(&w.dana, &w.s.beta).await?,
        Some(access::ApprovalLimit::UpTo(d("1000")))
    );
    let small = order(&w, &w.s.beta, &beta_buyer, "1000").await;
    let mid = order(&w, &w.s.beta, &beta_buyer, "5000").await;
    requested(submit(&beta_buyer, &w.s.beta, &small).await?);
    requested(submit(&beta_buyer, &w.s.beta, &mid).await?);

    // Within her Alpha limit, over her Beta one.
    assert_eq!(waiting(&w.dana, &w.s.beta).await, vec![small.id]);
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&w.dana, &w.s.beta, mid.id, None).await),
        403
    );
    approvals::approve::<PurchaseOrder>(&w.dana, &w.s.beta, small.id, None).await?;
    // And Beta's waiting POs never show in her Alpha list.
    assert!(!waiting(&w.dana, &w.s.alpha).await.contains(&mid.id));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Who is eligible
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_eligible_list_holds_only_this_companys_approvers_who_may_view(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    member_in(&w.s.beta, "Bet A", "beta@edges.test", &["purchase_manager"]).await?;
    let blind = member_in(&w.s.alpha, "Bl Ind", "blind@edges.test", &["purchase_manager"]).await?;
    deny(&w.s.alpha, &blind, Permission::PurchaseOrdersView).await?;
    // Approve with a limit but no view, through a custom group.
    let approvers_only = custom_group(
        &w.s.alpha,
        "Approvers only",
        &[Permission::PurchaseOrdersApprove],
        None,
        &[],
    )
    .await?;
    member_of(&approvers_only, &w.s.alpha, "No View", "noview@edges.test").await?;
    let roaming =
        create!(User::factory() { name: "Ro Aming", email: "roaming@edges.test", is_super_admin: true }).await?;
    let member_admin =
        create!(User::factory() { name: "Su Per", email: "super@edges.test", is_super_admin: true }).await?;
    join(&w.s.alpha, &member_admin).await?;

    let order = order(&w, &w.s.alpha, &w.rey, "75000").await;
    // Super admins are never offered (decided 2026-12-11), members or not.
    let names = eligible_names(&w.s.alpha, &order, Some(w.rey.id)).await;
    assert_eq!(names, vec!["Ana Reyes".to_owned()]);
    assert!(!names.contains(&roaming.name));

    // Asked about Beta, Alpha's PO has nobody.
    assert!(eligible_names(&w.s.beta, &order, Some(w.rey.id)).await.is_empty());

    // A member super admin may decide, and so may the creator's manager with approve-own.
    requested(submit(&w.rey, &w.s.alpha, &order).await?);
    approvals::approve::<PurchaseOrder>(&member_admin, &w.s.alpha, order.id, None).await?;
    Ok(())
}

#[laravel::test]
async fn approve_own_lets_the_creator_decide_someone_elses_request(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // Ana (approve-own) created it; Rey asks; Ana is offered and may decide.
    let order = order(&w, &w.s.alpha, &w.ana, "75000").await;
    assert_eq!(
        eligible_names(&w.s.alpha, &order, Some(w.rey.id)).await,
        vec!["Ana Reyes".to_owned()]
    );
    requested(submit(&w.rey, &w.s.alpha, &order).await?);
    assert_eq!(waiting(&w.ana, &w.s.alpha).await, vec![order.id]);
    approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, order.id, None).await?;

    // Dana created one and Rey asks: Dana (no approve-own) is never offered, though within her
    // limit, and she can't decide it; nor can Rey.
    let danas = order_again(&w, &w.dana, "10000").await;
    // Rey's own limit covers 10,000.00, so he approves at once: someone else must ask.
    let small = member_in(&w.s.alpha, "Sm All", "small@edges.test", &["purchase_user"]).await?;
    deny(&w.s.alpha, &small, Permission::PurchaseOrdersApprove).await?;
    requested(submit(&small, &w.s.alpha, &danas).await?);
    let names = eligible_names(&w.s.alpha, &danas, Some(small.id)).await;
    assert!(!names.contains(&"Dana Lim".to_owned()), "{names:?}");
    assert!(names.contains(&"Rey Quest".to_owned()), "{names:?}");
    assert!(!waiting(&w.dana, &w.s.alpha).await.contains(&danas.id));
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&w.dana, &w.s.alpha, danas.id, None).await),
        403
    );
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&small, &w.s.alpha, danas.id, None).await),
        403
    );
    approvals::approve::<PurchaseOrder>(&w.rey, &w.s.alpha, danas.id, None).await?;
    Ok(())
}

#[laravel::test]
async fn a_chosen_approver_must_be_eligible_and_a_refused_pick_writes_nothing(
    _app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    let blind = member_in(&w.s.alpha, "Bl Ind", "blind@edges.test", &["purchase_manager"]).await?;
    deny(&w.s.alpha, &blind, Permission::PurchaseOrdersView).await?;
    let roaming =
        create!(User::factory() { name: "Ro Aming", email: "roaming@edges.test", is_super_admin: true }).await?;
    let member_admin =
        create!(User::factory() { name: "Su Per", email: "super@edges.test", is_super_admin: true }).await?;
    join(&w.s.alpha, &member_admin).await?;
    let beta_boss = member_in(&w.s.beta, "Bet A", "beta@edges.test", &["purchase_manager"]).await?;
    let order = order(&w, &w.s.alpha, &w.rey, "75000").await;
    let before = written().await;

    // Over their limit (Dana), without view, a super admin (member or not), Beta's, the requester.
    for pick in [w.dana.id, blind.id, roaming.id, member_admin.id, beta_boss.id, w.rey.id] {
        let (field, message) = refusal(
            approvals::submit::<PurchaseOrder>(
                &w.rey,
                &w.s.alpha,
                order.id,
                Request {
                    note: Some("Please".into()),
                    approver_id: Some(pick),
                    ..Request::default()
                },
            )
            .await,
        );
        assert_eq!(field, "approver_id");
        assert_eq!(message, "Choose someone in Alpha who can approve this purchase order.");
    }
    assert_eq!(written().await, before);
    assert_eq!(reload(&order).await.state, PoState::Draft);
    assert_eq!(reload(&order).await.approval_id, None);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Steps on a request that is no longer open
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn steps_on_a_closed_request_are_refused_and_write_nothing(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let not_waiting = "This purchase order isn't waiting for approval.";

    // Withdrawn: approve, refuse and withdraw again are refused.
    let withdrawn = order(&w, &w.s.alpha, &w.rey, "75000").await;
    requested(submit(&w.rey, &w.s.alpha, &withdrawn).await?);
    approvals::withdraw::<PurchaseOrder>(&w.rey, &w.s.alpha, withdrawn.id, None).await?;
    let before = written().await;
    let (field, message) = refusal(approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, withdrawn.id, None).await);
    assert_eq!((field.as_str(), message.as_str()), ("approval", not_waiting));
    let (field, _) = refusal(approvals::refuse::<PurchaseOrder>(&w.ana, &w.s.alpha, withdrawn.id, None, "No").await);
    assert_eq!(field, "approval");
    let (field, _) = refusal(approvals::withdraw::<PurchaseOrder>(&w.ana, &w.s.alpha, withdrawn.id, None).await);
    assert_eq!(field, "approval");
    assert_eq!(written().await, before);
    assert_eq!(approval_of(&withdrawn).await.state, ApprovalState::Withdrawn);

    // Cancelled while waiting (Cancel closes the request, then sets the state): refused too.
    let cancelled = order(&w, &w.s.alpha, &w.rey, "75000").await;
    requested(submit(&w.rey, &w.s.alpha, &cancelled).await?);
    let locked = reload(&cancelled).await;
    audit::transaction(async || approvals::close_open_request(&locked, &w.ana).await).await?;
    set_po_state(&locked, PoState::Cancelled).await?;
    let before = written().await;
    let (field, _) = refusal(approvals::refuse::<PurchaseOrder>(&w.ana, &w.s.alpha, cancelled.id, None, "No").await);
    assert_eq!(field, "approval");
    let (field, _) = refusal(approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, cancelled.id, None).await);
    assert_eq!(field, "approval");
    let (field, _) = refusal(submit(&w.ana, &w.s.alpha, &cancelled).await);
    assert_eq!(field, "approval");
    assert_eq!(written().await, before);
    assert_eq!(reload(&cancelled).await.state, PoState::Cancelled);

    // Refused: approving or refusing again is refused; it's a draft again.
    let refused = order(&w, &w.s.alpha, &w.rey, "75000").await;
    requested(submit(&w.rey, &w.s.alpha, &refused).await?);
    approvals::refuse::<PurchaseOrder>(&w.ana, &w.s.alpha, refused.id, None, "Too dear").await?;
    let before = written().await;
    let (field, _) = refusal(approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, refused.id, None).await);
    assert_eq!(field, "approval");
    let (field, _) = refusal(approvals::refuse::<PurchaseOrder>(&w.ana, &w.s.alpha, refused.id, None, "Again").await);
    assert_eq!(field, "approval");
    assert_eq!(written().await, before);

    // Approved: approve, refuse and withdraw are refused, and so is asking again.
    let approved = order(&w, &w.s.alpha, &w.rey, "75000").await;
    requested(submit(&w.rey, &w.s.alpha, &approved).await?);
    approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, approved.id, None).await?;
    let before = written().await;
    let (field, _) = refusal(approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, approved.id, None).await);
    assert_eq!(field, "approval");
    let (field, _) = refusal(approvals::withdraw::<PurchaseOrder>(&w.rey, &w.s.alpha, approved.id, None).await);
    assert_eq!(field, "approval");
    let (field, _) = refusal(submit(&w.rey, &w.s.alpha, &approved).await);
    assert_eq!(field, "approval");
    assert_eq!(written().await, before);

    // A draft that was never asked has nothing to decide; closing nothing is fine.
    let draft = order(&w, &w.s.alpha, &w.rey, "75000").await;
    let (field, _) = refusal(approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, draft.id, None).await);
    assert_eq!(field, "approval");
    let before = written().await;
    audit::transaction(async || approvals::close_open_request(&draft, &w.ana).await).await?;
    assert_eq!(written().await, before);
    Ok(())
}

#[laravel::test]
async fn a_refused_po_can_be_asked_again_with_a_new_request(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = order(&w, &w.s.alpha, &w.rey, "75000").await;
    requested(submit(&w.rey, &w.s.alpha, &order).await?);
    let first = approval_of(&order).await;
    approvals::refuse::<PurchaseOrder>(&w.ana, &w.s.alpha, order.id, None, "Too dear").await?;

    requested(submit(&w.rey, &w.s.alpha, &order).await?);
    let second = approval_of(&order).await;
    assert_ne!(first.id, second.id);
    assert_eq!(second.state, ApprovalState::Open);
    assert_eq!(Approval::find_or_fail(first.id).await?.state, ApprovalState::Refused);
    // The bar now shows the open request, not the old refusal.
    let bar = approvals::bar(&w.ana, &w.s.alpha, &reload(&order).await).await?;
    let shown = bar.approval.expect("the request");
    assert_eq!((shown.id, shown.state), (second.id, ApprovalState::Open));
    assert_eq!(shown.decision_note, None);
    assert!(bar.can_decide);
    // Ana has two request notifications: the first was settled by her refusal.
    let to_ana = requests_for(&w.ana).await;
    assert_eq!(to_ana.len(), 2);
    assert!(to_ana[0].read_at.is_some() && to_ana[1].read_at.is_none());
    Ok(())
}

#[laravel::test]
async fn a_decision_settles_only_its_own_documents_requests(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let first = order(&w, &w.s.alpha, &w.rey, "75000").await;
    let second = order(&w, &w.s.alpha, &w.rey, "80000").await;
    requested(submit(&w.rey, &w.s.alpha, &first).await?);
    requested(submit(&w.rey, &w.s.alpha, &second).await?);
    approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, first.id, None).await?;
    for n in requests_for(&w.ana).await {
        if n.record_id == first.id {
            assert!(n.read_at.is_some());
        } else {
            assert_eq!(n.record_id, second.id);
            assert!(n.read_at.is_none(), "the other PO's request was marked read");
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The amount
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_tampered_total_changes_no_list_or_bar(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = order(&w, &w.s.alpha, &w.ana, "60000").await;
    let mut tampered = order.clone();
    audit::transaction(async || {
        update!(tampered {
            total: d("1.00"),
            untaxed_total: d("1.00")
        })
        .await
    })
    .await?;
    let tampered = reload(&order).await;

    // Dana (50,000.00) is never offered, her bar says over her limit.
    assert_eq!(
        eligible_names(&w.s.alpha, &tampered, Some(w.rey.id)).await,
        vec!["Ana Reyes".to_owned()]
    );
    let bar = approvals::bar(&w.dana, &w.s.alpha, &tampered).await?;
    assert!(!bar.can_approve);
    assert_eq!(bar.reasons[0].code, approvals::OVER_LIMIT);
    let rows: Value = app
        .get(format!("/alpha/approvers?type=purchase_order&id={}", order.id))
        .acting_as(&w.rey)
        .await
        .assert_ok()
        .json();
    assert_eq!(rows, json!([{ "id": w.ana.id, "name": "Ana Reyes" }]));

    requested(submit(&w.rey, &w.s.alpha, &tampered).await?);
    assert_eq!(approval_of(&order).await.amount, d("60000.00"));
    assert!(waiting(&w.dana, &w.s.alpha).await.is_empty());
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&w.dana, &w.s.alpha, order.id, None).await),
        403
    );
    Ok(())
}

#[laravel::test]
async fn a_line_changed_behind_a_waiting_request_is_judged_on_the_lines_when_deciding(
    _app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    let order = order(&w, &w.s.alpha, &w.ana, "40000").await;
    let small = member_in(&w.s.alpha, "Sm All", "small@edges.test", &["purchase_user"]).await?;
    deny(&w.s.alpha, &small, Permission::PurchaseOrdersApprove).await?;
    requested(submit(&small, &w.s.alpha, &order).await?);
    // A line raised in the database after the request (slice 5 refuses edits while waiting).
    let mut line = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(order.id))
        .first_or_fail()
        .await?;
    audit::transaction(async || {
        update!(line {
            unit_price: d("90000"),
            line_total: d("90000.00")
        })
        .await
    })
    .await?;
    // Waiting for me still goes by the amount asked (40,000.00), but deciding re-checks the
    // lines: Dana (50,000.00) is refused, never approving 90,000.00.
    assert_eq!(waiting(&w.dana, &w.s.alpha).await, vec![order.id]);
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&w.dana, &w.s.alpha, order.id, None).await),
        403
    );
    approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, order.id, None).await?;
    Ok(())
}

#[laravel::test]
async fn a_po_without_lines_is_never_approved_or_requested(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let empty = purchase_order(&w.s.alpha, &w.acme, &w.ana, Vec::new()).await?;
    let before = written().await;
    // Dana could approve 0.00 at once; Rey (over nothing, but asked) would request it.
    for user in [&w.dana, &w.rey, &w.ana] {
        let (field, message) = refusal(submit(user, &w.s.alpha, &empty).await);
        assert_eq!((field.as_str(), message.as_str()), ("approval", "Add a line first."));
    }
    assert_eq!(written().await, before);
    let empty = reload(&empty).await;
    assert_eq!((empty.state, empty.approval_id), (PoState::Draft, None));

    // The bar offers neither step.
    for user in [&w.dana, &w.rey] {
        let bar = approvals::bar(user, &w.s.alpha, &empty).await?;
        assert!(!bar.can_approve && !bar.can_request, "{}", user.name);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Request notes
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_request_note_is_trimmed_capped_and_refuses_hidden_characters(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = order(&w, &w.s.alpha, &w.rey, "75000").await;
    let ask = |note: &str| Request {
        note: Some(note.to_owned()),
        approver_id: None,
        ..Request::default()
    };
    let before = written().await;
    for bad in ["x".repeat(501), "Stock \u{202E}out".to_owned(), "a\u{0}b".to_owned()] {
        let (field, _) = refusal(approvals::submit::<PurchaseOrder>(&w.rey, &w.s.alpha, order.id, ask(&bad)).await);
        assert_eq!(field, "note");
    }
    let (_, message) =
        refusal(approvals::submit::<PurchaseOrder>(&w.rey, &w.s.alpha, order.id, ask(&"x".repeat(501))).await);
    assert_eq!(message, "The note may have at most 500 characters.");
    assert_eq!(written().await, before);

    // 500 characters (after trimming) is fine; a blank note is no note.
    requested(
        approvals::submit::<PurchaseOrder>(&w.rey, &w.s.alpha, order.id, ask(&format!("  {}  ", "é".repeat(500))))
            .await?,
    );
    assert_eq!(
        approval_of(&order).await.request_note.map(|n| n.chars().count()),
        Some(500)
    );
    approvals::withdraw::<PurchaseOrder>(&w.rey, &w.s.alpha, order.id, None).await?;
    requested(approvals::submit::<PurchaseOrder>(&w.rey, &w.s.alpha, order.id, ask(" \u{200B} ")).await?);
    assert_eq!(approval_of(&order).await.request_note, None);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn each_step_writes_one_entry_and_a_refused_step_none(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let looker = member_in(&w.s.alpha, "Lo Oker", "looker@edges.test", &["inventory_user"]).await?;
    let order = order(&w, &w.s.alpha, &w.rey, "75000").await;
    let count = async || {
        entries(PurchaseOrder::RECORD_TYPE, order.id)
            .await
            .expect("entries")
            .len()
    };
    let last = async || {
        entries(PurchaseOrder::RECORD_TYPE, order.id)
            .await
            .expect("entries")
            .pop()
            .expect("an entry")
    };
    let start = count().await;

    // Refused steps write nothing.
    let before = written().await;
    assert_eq!(status(submit(&looker, &w.s.alpha, &order).await), 403);
    let (field, _) = refusal(approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, order.id, None).await);
    assert_eq!(field, "approval");
    assert_eq!(written().await, before);

    // The PO routes (slice 7) set the actor from the request; here it is set by hand.
    audit::act_as(&w.rey);
    requested(
        approvals::submit::<PurchaseOrder>(
            &w.rey,
            &w.s.alpha,
            order.id,
            Request {
                note: Some("Runs out Friday".into()),
                approver_id: None,
                ..Request::default()
            },
        )
        .await?,
    );
    assert_eq!(count().await, start + 1);
    let entry = last().await;
    assert_eq!(entry.event, "po.approval_requested");
    assert_eq!(entry.company_id, Some(w.s.alpha.id));
    assert_eq!(entry.user_id, Some(w.rey.id));
    let note = entry.changes.0.iter().find(|c| c.field == "Note").expect("Note");
    assert_eq!(note.new.as_deref(), Some("Runs out Friday"));

    let before = written().await;
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&w.dana, &w.s.alpha, order.id, None).await),
        403
    );
    assert_eq!(
        status(approvals::withdraw::<PurchaseOrder>(&looker, &w.s.alpha, order.id, None).await),
        403
    );
    let (field, _) = refusal(approvals::refuse::<PurchaseOrder>(&w.ana, &w.s.alpha, order.id, None, " ").await);
    assert_eq!(field, "decision_note");
    assert_eq!(written().await, before);

    audit::act_as(&w.ana);
    approvals::refuse::<PurchaseOrder>(&w.ana, &w.s.alpha, order.id, None, "Too dear").await?;
    assert_eq!(count().await, start + 2);
    let entry = last().await;
    assert_eq!((entry.event.as_str(), entry.user_id), ("po.refused", Some(w.ana.id)));

    requested(submit(&w.rey, &w.s.alpha, &order).await?);
    approvals::withdraw::<PurchaseOrder>(&w.rey, &w.s.alpha, order.id, None).await?;
    assert_eq!(count().await, start + 4);
    let entry = last().await;
    assert_eq!(entry.event, "po.approval_withdrawn");
    let fields: Vec<&str> = entry.changes.0.iter().map(|c| c.field.as_str()).collect();
    assert!(fields.contains(&"State"), "{fields:?}");

    audit::act_as(&w.rey);
    requested(submit(&w.rey, &w.s.alpha, &order).await?);
    audit::act_as(&w.ana);
    approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, order.id, None).await?;
    assert_eq!(count().await, start + 6);
    let entry = last().await;
    assert_eq!((entry.event.as_str(), entry.user_id), ("po.approved", Some(w.ana.id)));
    let state = entry.changes.0.iter().find(|c| c.field == "State").expect("State");
    assert_eq!(state.new.as_deref(), Some("Approved"));

    // Approved at once: one po.approved entry.
    let at_once = order_again(&w, &w.ana, "100").await;
    let start = entries(PurchaseOrder::RECORD_TYPE, at_once.id).await?.len();
    assert!(matches!(
        submit(&w.rey, &w.s.alpha, &at_once).await?,
        Submitted::Approved
    ));
    let logged = entries(PurchaseOrder::RECORD_TYPE, at_once.id).await?;
    assert_eq!(logged.len(), start + 1);
    assert_eq!(logged.last().unwrap().event, "po.approved");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Waiting for me
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn waiting_for_me_holds_only_what_the_user_may_decide_now(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let member_admin =
        create!(User::factory() { name: "Su Per", email: "super@edges.test", is_super_admin: true }).await?;
    join(&w.s.alpha, &member_admin).await?;
    let denied = member_in(&w.s.alpha, "Den Ied", "denied@edges.test", &["purchase_manager"]).await?;
    deny(&w.s.alpha, &denied, Permission::PurchaseOrdersApprove).await?;
    let blind = member_in(&w.s.alpha, "Bl Ind", "blind@edges.test", &["purchase_manager"]).await?;
    deny(&w.s.alpha, &blind, Permission::PurchaseOrdersView).await?;
    // Nothing waits yet: an empty list, not an error.
    assert!(waiting(&w.dana, &w.s.alpha).await.is_empty());
    assert!(waiting(&member_admin, &w.s.alpha).await.is_empty());

    let reys = order(&w, &w.s.alpha, &w.rey, "60000").await; // Rey asks for his own
    let danas = order(&w, &w.s.alpha, &w.dana, "10000").await; // Dana created, Rey can't approve: Den asks
    let anas = order(&w, &w.s.alpha, &w.ana, "70000").await; // Ana created, Rey asks
    let beta_buyer = member_in(&w.s.beta, "Bu Yer", "buyer@edges.test", &["purchase_user"]).await?;
    let betas = order(&w, &w.s.beta, &beta_buyer, "10").await;
    requested(submit(&w.rey, &w.s.alpha, &reys).await?);
    requested(submit(&denied, &w.s.alpha, &danas).await?);
    requested(submit(&w.rey, &w.s.alpha, &anas).await?);
    requested(submit(&beta_buyer, &w.s.beta, &betas).await?);

    // Dana: nothing (over her limit, or her own).
    assert!(waiting(&w.dana, &w.s.alpha).await.is_empty());
    // Rey: Dana's 10,000.00 only (his own request is his).
    assert_eq!(waiting(&w.rey, &w.s.alpha).await, vec![danas.id]);
    // Ana (approve-own, no limit): every Alpha one, never Beta's.
    assert_eq!(waiting(&w.ana, &w.s.alpha).await, vec![reys.id, danas.id, anas.id]);
    // A super admin member: every Alpha one; asked from Beta, only Beta's.
    assert_eq!(
        waiting(&member_admin, &w.s.alpha).await,
        vec![reys.id, danas.id, anas.id]
    );
    assert_eq!(waiting(&member_admin, &w.s.beta).await, vec![betas.id]);
    // Denied approve, or no view: nothing.
    assert!(waiting(&denied, &w.s.alpha).await.is_empty());
    assert!(waiting(&blind, &w.s.alpha).await.is_empty());

    // Once decided, it leaves everyone's list.
    approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, danas.id, None).await?;
    assert!(waiting(&w.rey, &w.s.alpha).await.is_empty());
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn an_approver_who_lost_view_reads_a_redacted_line(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ben = member_in(
        &w.s.alpha,
        "Ben Cruz",
        "ben@edges.test",
        &["purchase_manager", "inventory_user"],
    )
    .await?;
    let order = order(&w, &w.s.alpha, &w.rey, "75000").await;
    requested(
        approvals::submit::<PurchaseOrder>(
            &w.rey,
            &w.s.alpha,
            order.id,
            Request {
                note: Some("Secret supplier deal".into()),
                approver_id: None,
                ..Request::default()
            },
        )
        .await?,
    );
    assert_eq!(requests_for(&ben).await.len(), 1);

    // Ben leaves the purchase groups but stays in Alpha (his permissions load first after this).
    let inventory = group(&w.s.alpha, "inventory_user").await?;
    audit::transaction(async || access::set_user_groups(&w.s.alpha, &ben, &[inventory.id]).await).await?;

    let shown = notifications::lines(&ben, requests_for(&ben).await).await?;
    let line = serde_json::to_value(&shown[0])?;
    assert_eq!(line["kind"], "approval_requested");
    assert_eq!(line["label"], Value::Null);
    assert_eq!(line["data"], json!({}));
    assert!(!line.to_string().contains(&order.number));
    assert!(!line.to_string().contains("75000"));

    // See all as Ben: the same.
    let response = app.get("/alpha/notifications").acting_as(&ben).await;
    let page = response.assert_ok().assert_inertia();
    let text = page.prop("notifications").expect("notifications").to_string();
    assert!(!text.contains(&order.number), "{text}");
    assert!(!text.contains("75000"), "{text}");
    assert!(!text.contains("Secret"), "{text}");
    Ok(())
}

#[laravel::test]
async fn lines_say_who_asked_and_who_decided(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = order(&w, &w.s.alpha, &w.rey, "75000.5").await;
    requested(submit(&w.rey, &w.s.alpha, &order).await?);
    let asked = notifications::lines(&w.ana, requests_for(&w.ana).await).await?;
    let line = serde_json::to_value(&asked[0])?;
    assert_eq!(line["actorName"], "Rey Quest");
    assert_eq!(line["label"], Value::String(order.number.clone()));
    assert_eq!(line["data"]["number"], Value::String(order.number.clone()));
    assert_eq!(line["data"]["amount"], "75000.50");
    assert_eq!(line["company"]["currency"], "PHP");
    assert!(line.get("decision").is_none());

    approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, order.id, None).await?;
    let decided: Vec<Notification> = notifications_of(&w.rey)
        .await?
        .into_iter()
        .filter(|n| n.kind == NotificationKind::ApprovalDecided)
        .collect();
    let line = serde_json::to_value(&notifications::lines(&w.rey, decided).await?[0])?;
    assert_eq!(line["actorName"], "Ana Reyes");
    assert_eq!(line["decision"], "approved");
    assert_eq!(line["data"]["number"], Value::String(order.number.clone()));
    assert!(line["data"].get("reason").is_none() || line["data"]["reason"].is_null());
    Ok(())
}

#[laravel::test]
async fn nobody_can_approve_names_the_companys_currency(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    use_currency(&w.s.beta, "USD").await?;
    let beta = Company::find_or_fail(w.s.beta.id).await?;
    assert_eq!(
        approvals::nobody_can_approve(&beta, &d("2000000")),
        "Nobody in Beta can approve $2,000,000.00."
    );
    use_currency(&w.s.beta, "SGD").await?;
    let beta = Company::find_or_fail(w.s.beta.id).await?;
    assert_eq!(
        approvals::nobody_can_approve(&beta, &d("75000.5")),
        "Nobody in Beta can approve SGD 75,000.50."
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The approvers JSON
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_approvers_json_leaves_out_the_asker_and_checks_access(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ben = member_in(&w.s.alpha, "Ben Cruz", "ben@edges.test", &["purchase_manager"]).await?;
    let order = order(&w, &w.s.alpha, &w.rey, "75000").await;
    let url = format!("/alpha/approvers?type=purchase_order&id={}", order.id);
    let names = |rows: Value| -> Vec<String> {
        rows.as_array()
            .expect("a list")
            .iter()
            .map(|row| row["name"].as_str().unwrap().to_owned())
            .collect()
    };

    // Ben asking sees Ana, not himself; Rey sees both. Never cached.
    let response = app.get(&url).acting_as(&ben).await;
    response.assert_ok().assert_header("cache-control", "private, no-store");
    assert_eq!(names(response.json()), vec!["Ana Reyes".to_owned()]);
    assert_eq!(
        names(app.get(&url).acting_as(&w.rey).await.assert_ok().json()),
        vec!["Ana Reyes".to_owned(), "Ben Cruz".to_owned()]
    );

    // Edit without view: 403. A Beta member: refused. A guest: no list.
    let editors = custom_group(&w.s.alpha, "Editors", &[Permission::PurchaseOrdersEdit], None, &[]).await?;
    let editor = member_of(&editors, &w.s.alpha, "Ed Itor", "editor@edges.test").await?;
    app.get(&url).acting_as(&editor).await.assert_forbidden();
    let beta_boss = member_in(&w.s.beta, "Bet A", "beta@edges.test", &["purchase_manager"]).await?;
    let status = app.get(&url).acting_as(&beta_boss).await.status().as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    let status = app.get(&url).await.status().as_u16();
    assert!(status == 401 || (300..400).contains(&status), "got {status}");

    // Missing or unknown ids: 404.
    for bad in [
        "/alpha/approvers?type=purchase_order".to_owned(),
        "/alpha/approvers?id=1".to_owned(),
        "/alpha/approvers?type=purchase_order&id=999999".to_owned(),
        format!("/alpha/approvers?type=PURCHASE_ORDER&id={}", order.id),
    ] {
        app.get(&bad).acting_as(&w.rey).await.assert_not_found();
    }
    Ok(())
}

#[laravel::test]
async fn the_61st_approvers_request_in_a_minute_gets_429(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = order(&w, &w.s.alpha, &w.rey, "75000").await;
    let url = format!("/alpha/approvers?type=purchase_order&id={}", order.id);
    app.freeze_time();
    for _ in 0..60 {
        app.get(&url).acting_as(&w.rey).await.assert_ok();
    }
    app.get(&url).acting_as(&w.rey).await.assert_status(429);
    // Another user has their own count.
    app.get(&url).acting_as(&w.dana).await.assert_ok();
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Review fixes (2026-12-11): every editor since the last approval is "own", stale requests, reason
// wording, super admins
// ---------------------------------------------------------------------------------------------

/// The PO with `user` added to its editors, as a save changing its lines does.
async fn edited_by(order: &PurchaseOrder, user: &User) -> PurchaseOrder {
    let mut order = reload(order).await;
    let mut editor_ids = order.editor_ids.0.clone();
    editor_ids.push(user.id);
    audit::transaction(async || {
        update!(order {
            editor_ids: Json(editor_ids.clone())
        })
        .await
    })
    .await
    .expect("lines changed");
    order
}

#[laravel::test]
async fn anyone_who_changed_the_lines_needs_approve_own(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let carl = member_in(&w.s.alpha, "Carl Diaz", "carl@edges.test", &["purchase_user"]).await?;

    // Dana (50,000.00, no approve-own) edited Carl's 10,000.00 draft: she can't approve it at once.
    let edited = order(&w, &w.s.alpha, &carl, "10000").await;
    let edited = edited_by(&edited, &w.dana).await;
    let codes: Vec<String> = approvals::bar(&w.dana, &w.s.alpha, &edited)
        .await?
        .reasons
        .into_iter()
        .map(|r| r.code)
        .collect();
    assert_eq!(codes, vec![approvals::OWN_DOCUMENT.to_owned()]);
    requested(submit(&w.dana, &w.s.alpha, &edited).await?);
    assert_eq!(approval_of(&edited).await.reasons.0[0].code, approvals::OWN_DOCUMENT);

    // Ana (approve-own) edited another of Carl's: she approves at once.
    let anas_edit = order(&w, &w.s.alpha, &carl, "10000").await;
    let anas_edit = edited_by(&anas_edit, &w.ana).await;
    assert!(matches!(
        submit(&w.ana, &w.s.alpha, &anas_edit).await?,
        Submitted::Approved
    ));

    // Carl asks for one Dana edited: Dana is never offered, never sees it waiting, can't decide it.
    let asked = order(&w, &w.s.alpha, &carl, "10000").await;
    let asked = edited_by(&asked, &w.dana).await;
    requested(submit(&carl, &w.s.alpha, &asked).await?);
    let names = eligible_names(&w.s.alpha, &asked, Some(carl.id)).await;
    assert!(!names.contains(&"Dana Lim".to_owned()), "{names:?}");
    assert!(names.contains(&"Rey Quest".to_owned()), "{names:?}");
    assert!(!waiting(&w.dana, &w.s.alpha).await.contains(&asked.id));
    assert!(waiting(&w.rey, &w.s.alpha).await.contains(&asked.id));
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&w.dana, &w.s.alpha, asked.id, None).await),
        403
    );
    let bar = approvals::bar(&w.dana, &w.s.alpha, &reload(&asked).await).await?;
    assert!(!bar.can_decide);
    approvals::approve::<PurchaseOrder>(&w.rey, &w.s.alpha, asked.id, None).await?;
    assert!(
        reload(&asked).await.editor_ids.0.is_empty(),
        "approving empties the editors"
    );

    // Dana edits, then Ana edits after her: Dana is still among its editors, so still her own.
    let both = order(&w, &w.s.alpha, &carl, "10000").await;
    let both = edited_by(&edited_by(&both, &w.dana).await, &w.ana).await;
    requested(submit(&carl, &w.s.alpha, &both).await?);
    assert!(!waiting(&w.dana, &w.s.alpha).await.contains(&both.id));
    assert!(
        !eligible_names(&w.s.alpha, &both, Some(carl.id))
            .await
            .contains(&"Dana Lim".to_owned())
    );
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&w.dana, &w.s.alpha, both.id, None).await),
        403
    );
    Ok(())
}

#[laravel::test]
async fn a_stale_open_request_is_never_decided_or_withdrawn(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let not_waiting = "This purchase order isn't waiting for approval.";
    // Forced: the PO moved on (cancelled, back to draft) while its request stayed open.
    for moved_to in [PoState::Cancelled, PoState::Draft] {
        let stale = order(&w, &w.s.alpha, &w.rey, "75000").await;
        requested(submit(&w.rey, &w.s.alpha, &stale).await?);
        set_po_state(&reload(&stale).await, moved_to).await?;
        let before = written().await;
        let (field, message) = refusal(approvals::approve::<PurchaseOrder>(&w.ana, &w.s.alpha, stale.id, None).await);
        assert_eq!((field.as_str(), message.as_str()), ("approval", not_waiting));
        let (field, _) = refusal(approvals::refuse::<PurchaseOrder>(&w.ana, &w.s.alpha, stale.id, None, "No").await);
        assert_eq!(field, "approval");
        let (field, _) = refusal(approvals::withdraw::<PurchaseOrder>(&w.rey, &w.s.alpha, stale.id, None).await);
        assert_eq!(field, "approval");
        assert_eq!(written().await, before, "{moved_to:?}");
        assert_eq!(reload(&stale).await.state, moved_to);
        assert_eq!(approval_of(&stale).await.state, ApprovalState::Open);
    }
    Ok(())
}

#[laravel::test]
async fn reasons_name_the_requester_and_show_the_limit_only_to_those_who_may_see_it(
    _app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    // Ana manages purchasing but not groups; Gil manages groups too.
    let gil = member_in(
        &w.s.alpha,
        "Gil Admin",
        "gil@edges.test",
        &[access::ADMINISTRATOR, "purchase_manager"],
    )
    .await?;
    let mine = order(&w, &w.s.alpha, &w.dana, "75000").await;
    requested(submit(&w.dana, &w.s.alpha, &mine).await?);
    let mine = reload(&mine).await;
    let texts = async |viewer: &User| -> Vec<String> {
        let bar = approvals::bar(viewer, &w.s.alpha, &mine).await.expect("a bar");
        bar.approval
            .expect("an approval")
            .reasons
            .into_iter()
            .map(|r| r.text)
            .collect()
    };
    assert_eq!(
        texts(&w.dana).await,
        vec!["Over your limit of 50,000.00", "Your own purchase order"]
    );
    assert_eq!(
        texts(&w.ana).await,
        vec!["Over Dana Lim's limit", "Dana Lim's own purchase order"]
    );
    assert_eq!(
        texts(&gil).await,
        vec!["Over Dana Lim's limit of 50,000.00", "Dana Lim's own purchase order"]
    );
    // The figure never reaches the page as its own field.
    let json = serde_json::to_value(approvals::bar(&w.ana, &w.s.alpha, &mine).await?).unwrap();
    assert!(json["approval"]["reasons"][0].get("limit").is_none());

    // Someone who can't approve at all, in the third person.
    let looker = member_in(&w.s.alpha, "Lo Oker", "looker@edges.test", &["purchase_user"]).await?;
    deny(&w.s.alpha, &looker, Permission::PurchaseOrdersApprove).await?;
    let theirs = order(&w, &w.s.alpha, &w.ana, "10").await;
    requested(submit(&looker, &w.s.alpha, &theirs).await?);
    let bar = approvals::bar(&w.ana, &w.s.alpha, &reload(&theirs).await).await?;
    let texts: Vec<String> = bar
        .approval
        .expect("an approval")
        .reasons
        .into_iter()
        .map(|r| r.text)
        .collect();
    assert_eq!(texts, vec!["Lo Oker can't approve purchase orders"]);
    let logged = entries(PurchaseOrder::RECORD_TYPE, theirs.id).await?;
    let reasons = logged
        .last()
        .and_then(|entry| {
            entry
                .changes
                .0
                .iter()
                .find(|c| c.field == "Reasons")
                .map(|c| c.new.clone())
        })
        .expect("Reasons");
    assert_eq!(reasons.as_deref(), Some("Lo Oker can't approve purchase orders"));
    Ok(())
}

#[laravel::test]
async fn a_cancelled_po_shows_no_refusal_on_its_bar(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let refused = order(&w, &w.s.alpha, &w.rey, "75000").await;
    requested(submit(&w.rey, &w.s.alpha, &refused).await?);
    approvals::refuse::<PurchaseOrder>(&w.ana, &w.s.alpha, refused.id, None, "Too dear").await?;
    let draft = reload(&refused).await;
    let bar = approvals::bar(&w.rey, &w.s.alpha, &draft).await?;
    assert_eq!(bar.approval.map(|a| a.state), Some(ApprovalState::Refused));

    let cancelled = set_po_state(&draft, PoState::Cancelled).await?;
    let bar = approvals::bar(&w.rey, &w.s.alpha, &cancelled).await?;
    assert!(bar.approval.is_none());
    assert!(!bar.can_approve && !bar.can_request && !bar.can_decide && !bar.can_withdraw);
    Ok(())
}

#[laravel::test]
async fn a_super_admin_is_never_asked_but_may_still_decide(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let member_admin =
        create!(User::factory() { name: "Su Per", email: "super@edges.test", is_super_admin: true }).await?;
    join(&w.s.beta, &member_admin).await?;
    // In Beta only the super admin could approve.
    let beta_buyer = member_in(&w.s.beta, "Bu Yer", "buyer@edges.test", &["purchase_user"]).await?;
    let betas = order(&w, &w.s.beta, &beta_buyer, "2000000").await;
    let (notified, nobody) = requested(submit(&beta_buyer, &w.s.beta, &betas).await?);
    assert!(notified.is_empty());
    assert_eq!(nobody.as_deref(), Some("Nobody in Beta can approve ₱2,000,000.00."));
    assert!(requests_for(&member_admin).await.is_empty());
    assert_eq!(waiting(&member_admin, &w.s.beta).await, vec![betas.id]);
    approvals::approve::<PurchaseOrder>(&member_admin, &w.s.beta, betas.id, None).await?;
    assert_eq!(reload(&betas).await.state, PoState::Approved);
    Ok(())
}

#[laravel::test]
async fn waiting_for_me_with_no_open_request_in_the_company_is_empty(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // An open request in Beta only: Alpha's approvers get an empty filter (no ids), not an error.
    let beta_buyer = member_in(&w.s.beta, "Bu Yer", "buyer@edges.test", &["purchase_user"]).await?;
    let betas = order(&w, &w.s.beta, &beta_buyer, "10").await;
    requested(submit(&beta_buyer, &w.s.beta, &betas).await?);
    order(&w, &w.s.alpha, &w.rey, "10").await;
    assert!(waiting(&w.ana, &w.s.alpha).await.is_empty());
    assert!(waiting(&w.dana, &w.s.alpha).await.is_empty());
    Ok(())
}

#[laravel::test]
async fn a_limit_lowered_after_the_request_began_counts_under_the_lock(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let at_once = order(&w, &w.s.alpha, &w.ana, "20000").await;
    let asked = order(&w, &w.s.alpha, &w.ana, "20000").await;
    let carl = member_in(&w.s.alpha, "Carl Diaz", "carl@edges.test", &["purchase_user"]).await?;
    deny(&w.s.alpha, &carl, Permission::PurchaseOrdersApprove).await?;
    requested(submit(&carl, &w.s.alpha, &asked).await?);

    // Dana's grants are cached for the request (a test is one) at 50,000.00 ...
    assert_eq!(
        access::po_approval_limit(&w.dana, &w.s.alpha).await?,
        Some(access::ApprovalLimit::UpTo(d("50000")))
    );
    // ... then an access save lowers the Users' limit to 10,000.00.
    set_approval_limit(&w.s.alpha, "purchase_user", Some("10000")).await?;
    assert_eq!(
        access::po_approval_limit(&w.dana, &w.s.alpha).await?,
        Some(access::ApprovalLimit::UpTo(d("50000"))),
        "still the cached limit"
    );

    // Under the lock the new limit counts: she can't approve 20,000.00 at once, nor decide it.
    requested(submit(&w.dana, &w.s.alpha, &at_once).await?);
    assert_eq!(
        approval_of(&at_once).await.reasons.0[0].limit.as_deref(),
        Some("10,000.00")
    );
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&w.dana, &w.s.alpha, asked.id, None).await),
        403
    );
    assert_eq!(reload(&asked).await.state, PoState::ToApprove);
    Ok(())
}
