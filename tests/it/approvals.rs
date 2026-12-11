//! Sprint 14 slice 2, the approvals engine: who may approve a PO (limits, own documents, super
//! admins, overrides), Approve at once or Request approval, Approve, Refuse and Withdraw under the
//! PO's lock, their history entries and notifications, Waiting for me, and the eligible approvers
//! JSON for the request dialog. The PO routes come in slice 7; these call `approvals::*` directly.

use crate::support::{
    TwoCompanies, entries, group, join, member_in, notifications_of, po_line, product, purchase_order, put_in_groups,
    set_approval_limit, set_po_state, supplier, two_companies,
};
use app::access::{self, Permission};
use app::approvals::{self, Request, Submitted};
use app::audit;
use app::models::{
    Approval, ApprovalState, Group, GroupUser, NotificationKind, Partner, PermissionOverride, PoState, Product,
    PurchaseOrder, User,
};
use app::notifications;
use laravel::model::{create, joined};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::Value;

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

/// Two companies; in Alpha, Purchase: User may approve up to 50,000.00 and Purchase: Manager
/// (approve-own) has no limit; dana is a User, ana a Manager. Acme Supply and a Hex bolt M8.
struct Setup {
    s: TwoCompanies,
    ana: User,
    dana: User,
    acme: Partner,
    bolt: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    users_may_approve(&s.alpha).await?;
    set_approval_limit(&s.alpha, "purchase_user", Some("50000")).await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@approvals.test", &["purchase_manager"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@approvals.test", &["purchase_user"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    Ok(Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    })
}

/// Gives the company's Purchase: User `purchase-orders:approve` on top of what it has.
async fn users_may_approve(company: &app::models::Company) -> laravel::Result<Group> {
    let users = group(company, "purchase_user").await?;
    let mut permissions: Vec<Permission> = access::permissions_given_by(company.id, &[users.id])
        .await?
        .into_iter()
        .collect();
    permissions.push(Permission::PurchaseOrdersApprove);
    audit::transaction(async || access::set_group_permissions(&users, &permissions).await).await?;
    Ok(users)
}

async fn custom_group(
    company: &app::models::Company,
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

async fn order_of(
    company: &app::models::Company,
    acme: &Partner,
    bolt: &Product,
    by: &User,
    total: &str,
) -> PurchaseOrder {
    purchase_order(company, acme, by, vec![po_line(bolt, "1", total)])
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

async fn submit(user: &User, company: &app::models::Company, order: &PurchaseOrder) -> laravel::Result<Submitted> {
    approvals::submit::<PurchaseOrder>(user, company, order.id, Request::default()).await
}

fn requested(submitted: Submitted) -> (Vec<String>, Option<String>) {
    match submitted {
        Submitted::Requested { notified, nobody } => (notified, nobody),
        Submitted::Approved => panic!("approved at once, expected a request"),
    }
}

async fn requests_for(user: &User) -> Vec<app::models::Notification> {
    notifications_of(user)
        .await
        .expect("notifications")
        .into_iter()
        .filter(|n| n.kind == NotificationKind::ApprovalRequested)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Limits
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_limit_approves_up_to_exactly_its_amount(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let exactly = order_of(&s.alpha, &acme, &bolt, &ana, "50000").await;
    let over = order_of(&s.alpha, &acme, &bolt, &ana, "50000.01").await;

    assert!(matches!(submit(&dana, &s.alpha, &exactly).await?, Submitted::Approved));
    let exactly = reload(&exactly).await;
    assert_eq!(exactly.state, PoState::Approved);
    assert!(exactly.approved_at.is_some());
    let approval = approval_of(&exactly).await;
    assert_eq!(approval.state, ApprovalState::Approved);
    assert_eq!(approval.decided_by, Some(dana.id));
    assert_eq!(approval.requested_by, Some(dana.id));
    assert_eq!(approval.amount, d("50000.00"));

    // Over her limit it goes to To approve, with the reason in her words.
    requested(submit(&dana, &s.alpha, &over).await?);
    assert_eq!(reload(&over).await.state, PoState::ToApprove);
    let approval = approval_of(&over).await;
    assert_eq!(approval.state, ApprovalState::Open);
    assert_eq!(approval.amount, d("50000.01"));
    let reasons: Vec<(&str, &str)> = approval
        .reasons
        .0
        .iter()
        .map(|r| (r.code.as_str(), r.text.as_str()))
        .collect();
    assert_eq!(reasons, vec![("over_limit", "Over your limit of 50,000.00")]);
    Ok(())
}

#[laravel::test]
async fn the_amount_is_the_sum_of_the_rounded_lines(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let order = purchase_order(
        &s.alpha,
        &acme,
        &ana,
        vec![
            po_line(&bolt, "1", "16666.67"),
            po_line(&bolt, "1", "16666.67"),
            po_line(&bolt, "1", "16666.66"),
        ],
    )
    .await?;
    assert!(matches!(submit(&dana, &s.alpha, &order).await?, Submitted::Approved));
    assert_eq!(approval_of(&order).await.amount, d("50000.00"));
    Ok(())
}

#[laravel::test]
async fn the_amount_comes_from_the_lines_not_the_stored_total(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let order = order_of(&s.alpha, &acme, &bolt, &ana, "60000").await;
    // A stale or tampered total never lets it through.
    let mut tampered = order.clone();
    audit::transaction(async || {
        laravel::model::update!(tampered {
            total: d("1.00"),
            untaxed_total: d("1.00")
        })
        .await
    })
    .await?;
    requested(submit(&dana, &s.alpha, &order).await?);
    assert_eq!(approval_of(&order).await.amount, d("60000.00"));
    Ok(())
}

#[laravel::test]
async fn the_highest_limit_among_groups_counts(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let big = custom_group(
        &s.alpha,
        "Big buyers",
        &[Permission::PurchaseOrdersView, Permission::PurchaseOrdersApprove],
        Some("200000"),
    )
    .await?;
    add_to(&big, &dana).await?;
    let no_limit = custom_group(
        &s.alpha,
        "Directors",
        &[Permission::PurchaseOrdersView, Permission::PurchaseOrdersApprove],
        None,
    )
    .await?;
    let director = member_in(&s.alpha, "Dir Ector", "dir@approvals.test", &[]).await?;
    add_to(&no_limit, &director).await?;
    // A limit on a group without approve gives nothing.
    let limited = custom_group(&s.alpha, "Viewers", &[Permission::PurchaseOrdersView], Some("900000")).await?;
    let viewer = member_in(&s.alpha, "Vi Ewer", "vi@approvals.test", &[]).await?;
    add_to(&limited, &viewer).await?;

    let order = order_of(&s.alpha, &acme, &bolt, &ana, "150000").await;
    assert!(matches!(submit(&dana, &s.alpha, &order).await?, Submitted::Approved));
    let huge = order_of(&s.alpha, &acme, &bolt, &ana, "5000000").await;
    assert!(matches!(submit(&director, &s.alpha, &huge).await?, Submitted::Approved));

    let other = order_of(&s.alpha, &acme, &bolt, &ana, "10").await;
    let reasons = approvals::reasons(&viewer, &s.alpha, &other, &d("10"), Some(viewer.id)).await?;
    assert_eq!(reasons[0].code, approvals::NO_PERMISSION);
    assert_eq!(reasons[0].text, "You can't approve purchase orders");
    Ok(())
}

#[laravel::test]
async fn own_purchase_orders_need_approve_own(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let admin =
        create!(User::factory() { name: "Su Per", email: "super@approvals.test", is_super_admin: true }).await?;
    join(&s.alpha, &admin).await?;

    let danas = order_of(&s.alpha, &acme, &bolt, &dana, "10000").await;
    requested(submit(&dana, &s.alpha, &danas).await?);
    let reasons = approval_of(&danas).await.reasons.0;
    assert_eq!(reasons.len(), 1);
    assert_eq!(
        (reasons[0].code.as_str(), reasons[0].text.as_str()),
        ("own_document", "Your own purchase order")
    );

    let anas = order_of(&s.alpha, &acme, &bolt, &ana, "1000000").await;
    assert!(matches!(submit(&ana, &s.alpha, &anas).await?, Submitted::Approved));

    let admins = order_of(&s.alpha, &acme, &bolt, &admin, "99999999").await;
    assert!(matches!(submit(&admin, &s.alpha, &admins).await?, Submitted::Approved));
    Ok(())
}

#[laravel::test]
async fn an_override_denying_approve_wins(_app: Application) -> laravel::Result<()> {
    let Setup { s, ana, acme, bolt, .. } = setup().await?;
    let denied = member_in(&s.alpha, "Den Ied", "denied@approvals.test", &["purchase_manager"]).await?;
    create!(PermissionOverride {
        company_id: s.alpha.id,
        user_id: denied.id,
        permission: Permission::PurchaseOrdersApprove.name(),
        granted: false,
    })
    .await?;
    let order = order_of(&s.alpha, &acme, &bolt, &ana, "10").await;
    requested(submit(&denied, &s.alpha, &order).await?);
    assert_eq!(approval_of(&order).await.reasons.0[0].code, approvals::NO_PERMISSION);
    // Nor is the denied member notified or offered.
    assert!(requests_for(&denied).await.is_empty());
    Ok(())
}

#[laravel::test]
async fn approve_own_alone_never_approves(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let own_only = custom_group(
        &s.alpha,
        "Own only",
        &[
            Permission::PurchaseOrdersView,
            Permission::PurchaseOrdersEdit,
            Permission::PurchaseOrdersApproveOwn,
        ],
        None,
    )
    .await?;
    let buyer = member_in(&s.alpha, "Own Er", "owner@approvals.test", &[]).await?;
    add_to(&own_only, &buyer).await?;
    let order = order_of(&s.alpha, &acme, &bolt, &buyer, "10").await;
    requested(submit(&buyer, &s.alpha, &order).await?);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Request, approve, refuse, withdraw
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_request_notifies_only_eligible_approvers_here(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    // Another Manager in Alpha, one in Beta, and a Manager in Alpha who may not view POs.
    let ben = member_in(&s.alpha, "Ben Cruz", "ben@approvals.test", &["purchase_manager"]).await?;
    let beta_boss = member_in(&s.beta, "Bet A", "beta@approvals.test", &["purchase_manager"]).await?;
    let blind = member_in(&s.alpha, "Bl Ind", "blind@approvals.test", &["purchase_manager"]).await?;
    create!(PermissionOverride {
        company_id: s.alpha.id,
        user_id: blind.id,
        permission: Permission::PurchaseOrdersView.name(),
        granted: false,
    })
    .await?;
    // Another User (50,000.00) can't cover 75,000.00.
    let small = member_in(&s.alpha, "Sm All", "small@approvals.test", &["purchase_user"]).await?;

    let order = order_of(&s.alpha, &acme, &bolt, &dana, "75000").await;
    let (notified, nobody) = requested(
        approvals::submit::<PurchaseOrder>(
            &dana,
            &s.alpha,
            order.id,
            Request {
                note: Some("  Urgent: stock runs out Friday  ".into()),
                approver_id: None,
                ..Request::default()
            },
        )
        .await?,
    );
    assert_eq!(notified, vec!["Ana Reyes".to_owned(), "Ben Cruz".to_owned()]);
    assert_eq!(nobody, None);
    for user in [&dana, &beta_boss, &blind, &small] {
        assert!(requests_for(user).await.is_empty(), "{} was notified", user.name);
    }
    let to_ana = requests_for(&ana).await;
    assert_eq!(to_ana.len(), 1);
    assert_eq!(to_ana[0].company_id, s.alpha.id);
    assert_eq!(to_ana[0].actor_name, "Dana Lim");
    assert_eq!(to_ana[0].data.0.number.as_deref(), Some(order.number.as_str()));
    assert_eq!(to_ana[0].data.0.amount.as_deref(), Some("75000.00"));
    assert_eq!(requests_for(&ben).await.len(), 1);
    assert_eq!(
        approval_of(&order).await.request_note.as_deref(),
        Some("Urgent: stock runs out Friday")
    );

    // The history entry: state, amount, reasons and note in one.
    let logged = entries(PurchaseOrder::RECORD_TYPE, order.id).await?;
    let entry = logged.last().expect("an entry");
    assert_eq!(entry.event, "po.approval_requested");
    let fields: Vec<&str> = entry.changes.0.iter().map(|c| c.field.as_str()).collect();
    for field in ["State", "Amount", "Reasons", "Note"] {
        assert!(fields.contains(&field), "{field} in {fields:?}");
    }
    let amount = entry.changes.0.iter().find(|c| c.field == "Amount").expect("Amount");
    assert_eq!(amount.new.as_deref(), Some("75,000.00"));
    let reasons = entry.changes.0.iter().find(|c| c.field == "Reasons").expect("Reasons");
    // Read by anyone who may view the PO: about the requester, without her limit.
    assert_eq!(
        reasons.new.as_deref(),
        Some("Over Dana Lim's limit; Dana Lim's own purchase order")
    );

    // Ben decides: Dana hears, and Ana's request is marked read.
    approvals::approve::<PurchaseOrder>(&ben, &s.alpha, order.id, None).await?;
    assert!(requests_for(&ana).await.iter().all(|n| n.read_at.is_some()));
    let decided: Vec<_> = notifications_of(&dana)
        .await?
        .into_iter()
        .filter(|n| n.kind == NotificationKind::ApprovalDecided)
        .collect();
    assert_eq!(decided.len(), 1);
    assert_eq!(decided[0].actor_name, "Ben Cruz");
    assert_eq!(decided[0].data.0.reason, None);
    assert_eq!(decided[0].data.0.decision.as_deref(), Some("approved"));
    let order = reload(&order).await;
    assert_eq!(order.state, PoState::Approved);
    assert!(order.approved_at.is_some());
    let approval = approval_of(&order).await;
    assert_eq!(
        (approval.state, approval.decided_by),
        (ApprovalState::Approved, Some(ben.id))
    );
    assert_eq!(
        entries(PurchaseOrder::RECORD_TYPE, order.id)
            .await?
            .last()
            .unwrap()
            .event,
        "po.approved"
    );

    // Approving it again is refused.
    let (field, message) = refusal(approvals::approve::<PurchaseOrder>(&ana, &s.alpha, order.id, None).await);
    assert_eq!(field, "approval");
    assert_eq!(message, "This purchase order isn't waiting for approval.");
    let (field, _) = refusal(submit(&ana, &s.alpha, &order).await);
    assert_eq!(field, "approval");
    Ok(())
}

#[laravel::test]
async fn a_chosen_approver_is_the_only_one_notified(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let ben = member_in(&s.alpha, "Ben Cruz", "ben@approvals.test", &["purchase_manager"]).await?;
    let order = order_of(&s.alpha, &acme, &bolt, &dana, "75000").await;
    let pick = |approver_id| Request {
        note: None,
        approver_id: Some(approver_id),
        ..Request::default()
    };

    // Someone who can't approve it, or isn't in Alpha, is refused.
    let beta_boss = member_in(&s.beta, "Bet A", "beta@approvals.test", &["purchase_manager"]).await?;
    for refused in [dana.id, beta_boss.id, 999_999] {
        let (field, message) =
            refusal(approvals::submit::<PurchaseOrder>(&dana, &s.alpha, order.id, pick(refused)).await);
        assert_eq!(field, "approver_id");
        assert_eq!(message, "Choose someone in Alpha who can approve this purchase order.");
    }
    assert_eq!(reload(&order).await.state, PoState::Draft);

    let (notified, _) = requested(approvals::submit::<PurchaseOrder>(&dana, &s.alpha, order.id, pick(ben.id)).await?);
    assert_eq!(notified, vec!["Ben Cruz".to_owned()]);
    assert!(requests_for(&ana).await.is_empty());
    assert_eq!(approval_of(&order).await.approver_id, Some(ben.id));
    // Another eligible approver may still decide.
    approvals::approve::<PurchaseOrder>(&ana, &s.alpha, order.id, None).await?;
    assert_eq!(reload(&order).await.state, PoState::Approved);
    assert!(requests_for(&ben).await.iter().all(|n| n.read_at.is_some()));
    Ok(())
}

#[laravel::test]
async fn nobody_in_the_company_can_approve_it(_app: Application) -> laravel::Result<()> {
    let Setup {
        s, dana, acme, bolt, ..
    } = setup().await?;
    // In Alpha, Ana (Manager, no limit) can.
    let order = order_of(&s.alpha, &acme, &bolt, &dana, "2000000").await;
    let (notified, nobody) = requested(submit(&dana, &s.alpha, &order).await?);
    assert_eq!(notified, vec!["Ana Reyes".to_owned()]);
    assert_eq!(nobody, None);

    // In Beta nobody approves POs at all.
    let beta_buyer = member_in(&s.beta, "Bu Yer", "buyer@approvals.test", &["purchase_user"]).await?;
    let beta_order = order_of(&s.beta, &acme, &bolt, &beta_buyer, "2000000").await;
    let (notified, nobody) = requested(submit(&beta_buyer, &s.beta, &beta_order).await?);
    assert!(notified.is_empty());
    assert_eq!(nobody.as_deref(), Some("Nobody in Beta can approve ₱2,000,000.00."));
    assert_eq!(reload(&beta_order).await.state, PoState::ToApprove);
    Ok(())
}

#[laravel::test]
async fn the_requester_and_creator_cannot_decide_their_own(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let other_user = member_in(&s.alpha, "Ot Her", "other@approvals.test", &["purchase_user"]).await?;
    // Created by dana, requested by other_user: neither may decide it, even within the limit.
    let order = order_of(&s.alpha, &acme, &bolt, &dana, "60000").await;
    requested(submit(&other_user, &s.alpha, &order).await?);
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&other_user, &s.alpha, order.id, None).await),
        403
    );
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&dana, &s.alpha, order.id, None).await),
        403
    );
    assert_eq!(
        status(approvals::refuse::<PurchaseOrder>(&dana, &s.alpha, order.id, None, "No").await),
        403
    );
    approvals::approve::<PurchaseOrder>(&ana, &s.alpha, order.id, None).await?;
    Ok(())
}

#[laravel::test]
async fn refusing_needs_a_reason_and_sends_it_back_to_draft(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let order = order_of(&s.alpha, &acme, &bolt, &dana, "75000").await;
    requested(submit(&dana, &s.alpha, &order).await?);

    for blank in ["", "   ", "\u{200B}"] {
        let (field, message) = refusal(approvals::refuse::<PurchaseOrder>(&ana, &s.alpha, order.id, None, blank).await);
        assert_eq!((field.as_str(), message.as_str()), ("decision_note", "Give a reason."));
    }
    let (field, _) =
        refusal(approvals::refuse::<PurchaseOrder>(&ana, &s.alpha, order.id, None, "Price \u{202E}high").await);
    assert_eq!(field, "decision_note");
    let (field, message) =
        refusal(approvals::refuse::<PurchaseOrder>(&ana, &s.alpha, order.id, None, &"x".repeat(501)).await);
    assert_eq!(message, "The reason may have at most 500 characters.");
    assert_eq!(field, "decision_note");
    assert_eq!(reload(&order).await.state, PoState::ToApprove);

    approvals::refuse::<PurchaseOrder>(&ana, &s.alpha, order.id, None, " Price too high ").await?;
    let order = reload(&order).await;
    assert_eq!(order.state, PoState::Draft);
    let approval = approval_of(&order).await;
    assert_eq!(approval.state, ApprovalState::Refused);
    assert_eq!(approval.decision_note.as_deref(), Some("Price too high"));
    assert_eq!(approval.decided_by, Some(ana.id));

    let told: Vec<_> = notifications_of(&dana)
        .await?
        .into_iter()
        .filter(|n| n.kind == NotificationKind::ApprovalDecided)
        .collect();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].data.0.reason.as_deref(), Some("Price too high"));
    assert!(requests_for(&ana).await.iter().all(|n| n.read_at.is_some()));

    let entry = entries(PurchaseOrder::RECORD_TYPE, order.id).await?.pop().unwrap();
    assert_eq!(entry.event, "po.refused");
    let reason = entry.changes.0.iter().find(|c| c.field == "Reason").expect("Reason");
    assert_eq!(reason.new.as_deref(), Some("Price too high"));
    assert!(entry.changes.0.iter().any(|c| c.field == "State"));

    // The bar shows the refusal on the draft until it's asked again.
    let bar = approvals::bar(&dana, &s.alpha, &order).await?;
    let shown = bar.approval.expect("the refused approval");
    assert_eq!(shown.state, ApprovalState::Refused);
    assert_eq!(shown.decision_note.as_deref(), Some("Price too high"));
    assert!(bar.can_request);
    Ok(())
}

#[laravel::test]
async fn withdrawing_takes_it_back_to_draft(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let order = order_of(&s.alpha, &acme, &bolt, &dana, "75000").await;
    requested(submit(&dana, &s.alpha, &order).await?);

    // Someone who neither asked nor may edit POs can't.
    let viewer = custom_group(&s.alpha, "Viewers", &[Permission::PurchaseOrdersView], None).await?;
    let looker = member_in(&s.alpha, "Lo Oker", "looker@approvals.test", &[]).await?;
    add_to(&viewer, &looker).await?;
    assert_eq!(
        status(approvals::withdraw::<PurchaseOrder>(&looker, &s.alpha, order.id, None).await),
        403
    );

    approvals::withdraw::<PurchaseOrder>(&dana, &s.alpha, order.id, None).await?;
    let order = reload(&order).await;
    assert_eq!(order.state, PoState::Draft);
    let approval = approval_of(&order).await;
    assert_eq!(
        (approval.state, approval.decided_by),
        (ApprovalState::Withdrawn, Some(dana.id))
    );
    let open = Approval::query()
        .filter(Approval::record_id.eq(order.id) & Approval::state.eq(ApprovalState::Open))
        .count()
        .await?;
    assert_eq!(open, 0);
    assert!(requests_for(&ana).await.iter().all(|n| n.read_at.is_some()));
    assert_eq!(
        entries(PurchaseOrder::RECORD_TYPE, order.id)
            .await?
            .last()
            .unwrap()
            .event,
        "po.approval_withdrawn"
    );
    let (field, _) = refusal(approvals::withdraw::<PurchaseOrder>(&dana, &s.alpha, order.id, None).await);
    assert_eq!(field, "approval");

    // Someone with edit may withdraw another's request.
    requested(submit(&dana, &s.alpha, &order).await?);
    let editor = member_in(&s.alpha, "Ed Itor", "editor@approvals.test", &["purchase_user"]).await?;
    approvals::withdraw::<PurchaseOrder>(&editor, &s.alpha, order.id, None).await?;
    Ok(())
}

#[laravel::test]
async fn closed_purchase_orders_take_no_approval_steps(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let cancelled = order_of(&s.alpha, &acme, &bolt, &dana, "10").await;
    set_po_state(&cancelled, PoState::Cancelled).await?;
    let (field, _) = refusal(submit(&ana, &s.alpha, &cancelled).await);
    assert_eq!(field, "approval");
    let (field, _) = refusal(approvals::approve::<PurchaseOrder>(&ana, &s.alpha, cancelled.id, None).await);
    assert_eq!(field, "approval");
    Ok(())
}

#[laravel::test]
async fn cancel_closes_the_open_request(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let order = order_of(&s.alpha, &acme, &bolt, &dana, "75000").await;
    requested(submit(&dana, &s.alpha, &order).await?);
    let locked = reload(&order).await;
    audit::transaction(async || approvals::close_open_request(&locked, &ana).await).await?;
    let approval = approval_of(&order).await;
    assert_eq!(
        (approval.state, approval.decided_by),
        (ApprovalState::Withdrawn, Some(ana.id))
    );
    assert!(requests_for(&ana).await.iter().all(|n| n.read_at.is_some()));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Companies
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn another_companys_po_is_never_reached(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let beta_buyer = member_in(&s.beta, "Bu Yer", "buyer@approvals.test", &["purchase_user"]).await?;
    let beta_order = order_of(&s.beta, &acme, &bolt, &beta_buyer, "10").await;
    requested(submit(&beta_buyer, &s.beta, &beta_order).await?);

    // From Alpha, Beta's PO is not found.
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&ana, &s.alpha, beta_order.id, None).await),
        404
    );
    assert_eq!(
        status(approvals::withdraw::<PurchaseOrder>(&ana, &s.alpha, beta_order.id, None).await),
        404
    );
    assert_eq!(
        status(approvals::submit::<PurchaseOrder>(&ana, &s.alpha, beta_order.id, Request::default()).await),
        404
    );

    // Alpha's limit doesn't apply in Beta: dana is in Beta with no purchase groups.
    join(&s.beta, &dana).await?;
    put_in_groups(&s.beta, &dana, &["inventory_user"]).await?;
    assert_eq!(
        status(approvals::approve::<PurchaseOrder>(&dana, &s.beta, beta_order.id, None).await),
        403
    );
    assert_eq!(reload(&beta_order).await.state, PoState::ToApprove);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Waiting for me
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn waiting_for_me_lists_only_what_the_user_could_approve(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let other = member_in(&s.alpha, "Ot Her", "other@approvals.test", &["purchase_user"]).await?;
    let small = order_of(&s.alpha, &acme, &bolt, &other, "10000").await; // other's own
    let big = order_of(&s.alpha, &acme, &bolt, &other, "75000").await;
    let danas = order_of(&s.alpha, &acme, &bolt, &dana, "10000").await;
    requested(submit(&other, &s.alpha, &small).await?);
    requested(submit(&other, &s.alpha, &big).await?);
    requested(submit(&dana, &s.alpha, &danas).await?);
    let beta_buyer = member_in(&s.beta, "Bu Yer", "buyer@approvals.test", &["purchase_user"]).await?;
    let beta_order = order_of(&s.beta, &acme, &bolt, &beta_buyer, "10").await;
    requested(submit(&beta_buyer, &s.beta, &beta_order).await?);

    let waiting = async |user: &User| -> Vec<i64> {
        let condition = approvals::waiting_for::<PurchaseOrder>(user, &s.alpha)
            .await
            .expect("a condition");
        PurchaseOrder::query()
            .filter(PurchaseOrder::company_id.eq(s.alpha.id))
            .filter(condition)
            .order_by(PurchaseOrder::id)
            .pluck(PurchaseOrder::id)
            .await
            .expect("ids")
    };
    // Dana: other's small one (within 50,000.00, not hers); not the big one, not her own.
    assert_eq!(waiting(&dana).await, vec![small.id]);
    // Ana: everything waiting in Alpha.
    assert_eq!(waiting(&ana).await, vec![small.id, big.id, danas.id]);
    // Someone who can't approve: nothing.
    let looker = member_in(&s.alpha, "Lo Oker", "looker@approvals.test", &["inventory_user"]).await?;
    assert!(waiting(&looker).await.is_empty());
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Notification lines
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn approval_lines_are_redacted_without_view_but_keep_the_decision(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let order = order_of(&s.alpha, &acme, &bolt, &dana, "75000").await;
    requested(submit(&dana, &s.alpha, &order).await?);
    approvals::refuse::<PurchaseOrder>(&ana, &s.alpha, order.id, None, "Price too high").await?;

    let shown = notifications::lines(&dana, notifications_of(&dana).await?).await?;
    let line = serde_json::to_value(&shown[0]).unwrap();
    assert_eq!(line["kind"], "approval_decided");
    assert_eq!(line["decision"], "refused");
    assert_eq!(line["label"], Value::String(order.number.clone()));
    assert_eq!(line["data"]["reason"], "Price too high");
    assert_eq!(line["data"]["decision"], "refused");
    assert_eq!(line["data"]["number"], Value::String(order.number.clone()));

    // Without purchase-orders:view (permissions load once per test, so another member): no
    // number, no amount.
    let blind = member_in(&s.alpha, "Bl Ind", "blind@approvals.test", &["inventory_user"]).await?;
    let to_blind = notifications::send(
        Some(&ana),
        blind.id,
        &s.alpha,
        NotificationKind::ApprovalRequested,
        &app::records::Target::PurchaseOrder(order.clone()),
        app::models::NotificationData {
            number: Some(order.number.clone()),
            amount: Some("75000.00".into()),
            ..Default::default()
        },
    )
    .await?;
    let shown = notifications::lines(&blind, vec![to_blind]).await?;
    let line = serde_json::to_value(&shown[0]).unwrap();
    assert_eq!(line["label"], Value::Null);
    assert_eq!(line["data"], serde_json::json!({}));
    assert!(line.get("decision").is_none());
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The approval bar
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_bar_says_what_each_viewer_may_do(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    let order = order_of(&s.alpha, &acme, &bolt, &dana, "75000").await;

    let bar = approvals::bar(&dana, &s.alpha, &order).await?;
    assert!(!bar.can_approve && bar.can_request);
    let codes: Vec<&str> = bar.reasons.iter().map(|r| r.code.as_str()).collect();
    assert_eq!(codes, vec!["over_limit", "own_document"]);
    assert!(bar.approval.is_none());
    let bar = approvals::bar(&ana, &s.alpha, &order).await?;
    assert!(bar.can_approve && !bar.can_request && bar.reasons.is_empty());

    requested(submit(&dana, &s.alpha, &order).await?);
    let order = reload(&order).await;
    let bar = approvals::bar(&dana, &s.alpha, &order).await?;
    assert!(bar.requested_by_me && bar.can_withdraw && !bar.can_decide);
    let bar = approvals::bar(&ana, &s.alpha, &order).await?;
    assert!(bar.can_decide && !bar.requested_by_me);
    let json = serde_json::to_value(&bar).unwrap();
    assert_eq!(json["approval"]["state"], "open");
    assert_eq!(json["approval"]["amount"], "75000.00");
    assert_eq!(json["approval"]["requestedBy"], "Dana Lim");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Eligible approvers (JSON)
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_request_dialog_lists_eligible_approvers(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        ana,
        dana,
        acme,
        bolt,
    } = setup().await?;
    member_in(&s.alpha, "Ben Cruz", "ben@approvals.test", &["purchase_manager"]).await?;
    // A User (50,000.00) can't cover it.
    member_in(&s.alpha, "Sm All", "small@approvals.test", &["purchase_user"]).await?;
    let order = order_of(&s.alpha, &acme, &bolt, &dana, "75000").await;
    let url = format!("/alpha/approvers?type=purchase_order&id={}", order.id);

    let response = app.get(&url).acting_as(&dana).await;
    let rows: Value = response.assert_ok().json();
    let names: Vec<String> = rows
        .as_array()
        .expect("a list")
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, vec!["Ana Reyes".to_owned(), "Ben Cruz".to_owned()]);
    assert_eq!(rows[0]["id"], ana.id);

    // Without the request permission (edit): 403. Another company's PO: 404. Unknown type: 404.
    let viewer = custom_group(&s.alpha, "Viewers", &[Permission::PurchaseOrdersView], None).await?;
    let looker = member_in(&s.alpha, "Lo Oker", "looker@approvals.test", &[]).await?;
    add_to(&viewer, &looker).await?;
    app.get(&url).acting_as(&looker).await.assert_forbidden();

    let beta_order = order_of(&s.beta, &acme, &bolt, &s.beta_user, "10").await;
    app.get(format!("/alpha/approvers?type=purchase_order&id={}", beta_order.id))
        .acting_as(&dana)
        .await
        .assert_not_found();
    app.get(format!("/alpha/approvers?type=product&id={}", bolt.id))
        .acting_as(&dana)
        .await
        .assert_not_found();
    app.get(format!("/beta/approvers?type=purchase_order&id={}", beta_order.id))
        .acting_as(&dana)
        .await
        .assert_forbidden();
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The dev seeder
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_seeder_leaves_alphas_pos_in_each_approval_state(app: Application) -> laravel::Result<()> {
    use app::models::Company;
    use app::seeders;

    let _disk = laravel::storage::fake("local")?;
    app.seed(seeders::database).await;
    let alpha = Company::query()
        .filter(Company::code.eq("alpha"))
        .first_or_fail()
        .await?;
    let user = async |email: &str| User::query().filter(User::email.eq(email)).first_or_fail().await;
    let (ana, dana) = (user("ana@flux.test").await?, user("dana@flux.test").await?);

    let orders = PurchaseOrder::query()
        .filter(PurchaseOrder::company_id.eq(alpha.id))
        .order_by(PurchaseOrder::id)
        .get()
        .await?;
    let states: Vec<PoState> = orders.iter().map(|order| order.state).collect();
    for state in [
        PoState::Draft,
        PoState::ToApprove,
        PoState::Approved,
        PoState::Cancelled,
    ] {
        assert!(states.contains(&state), "{state:?} in {states:?}");
    }
    let refused = Approval::query()
        .filter(Approval::company_id.eq(alpha.id) & Approval::state.eq(ApprovalState::Refused))
        .first_or_fail()
        .await?;
    let back = orders
        .iter()
        .find(|o| o.approval_id == Some(refused.id))
        .expect("the refused PO");
    assert_eq!(back.state, PoState::Draft);
    assert!(refused.decision_note.is_some());

    // Dana approves up to 50,000.00 through Purchase: User; Ana has no limit as a Manager.
    assert_eq!(
        access::po_approval_limit(&dana, &alpha).await?,
        Some(access::ApprovalLimit::UpTo(d("50000.00")))
    );
    assert_eq!(
        access::po_approval_limit(&ana, &alpha).await?,
        Some(access::ApprovalLimit::Unlimited)
    );
    // Ana has the request in her bell, Dana the refusal.
    assert_eq!(requests_for(&ana).await.len(), 1);
    assert!(
        notifications_of(&dana)
            .await?
            .iter()
            .any(|n| n.kind == NotificationKind::ApprovalDecided
                && n.data.0.reason.is_some()
                && n.data.0.decision.as_deref() == Some("refused"))
    );
    Ok(())
}
