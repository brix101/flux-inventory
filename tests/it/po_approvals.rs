//! Sprint 14 slice 7, PO approvals on the page: the approval routes (`POST` approve at once or
//! request, `PUT` approve or refuse, `DELETE` withdraw) in the named form `approval`, Back to
//! draft, Cancel from To approve, the approval bar's props and Waiting for me on the list, with
//! company isolation, permissions, the throttle and history.

use crate::support::{
    TwoCompanies, entries, group, member_in, notifications_of, po_line, product, purchase_order, set_approval_limit,
    supplier, two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::models::{
    Approval, ApprovalState, Group, GroupUser, NotificationKind, Partner, PoState, Product, PurchaseOrder,
    PurchaseOrderLine, User,
};
use app::purchase_order_list;
use laravel::model::{create, joined, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Alpha and Beta. In Alpha, Purchase: User may approve up to 50,000.00 (dana) and Purchase:
/// Manager has no limit and approve-own (ana); Vic is a Viewer. Bea manages purchasing in Beta.
/// Acme Supply and a Hex bolt M8.
struct Setup {
    s: TwoCompanies,
    ana: User,
    dana: User,
    vic: User,
    bea: User,
    acme: Partner,
    bolt: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let users = group(&s.alpha, "purchase_user").await?;
    let mut permissions: Vec<Permission> = access::permissions_given_by(s.alpha.id, &[users.id])
        .await?
        .into_iter()
        .collect();
    permissions.push(Permission::PurchaseOrdersApprove);
    audit::transaction(async || access::set_group_permissions(&users, &permissions).await).await?;
    set_approval_limit(&s.alpha, "purchase_user", Some("50000")).await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@po-approvals.test", &["purchase_manager"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@po-approvals.test", &["purchase_user"]).await?;
    let vic = member_in(&s.alpha, "Vic Viewer", "vic@po-approvals.test", &["viewer"]).await?;
    let bea = member_in(&s.beta, "Bea Boss", "bea@po-approvals.test", &["purchase_manager"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    Ok(Setup {
        s,
        ana,
        dana,
        vic,
        bea,
        acme,
        bolt,
    })
}

/// Rex may create and edit POs in Alpha but not approve them, so his requests always wait.
async fn requester(company: &app::models::Company) -> laravel::Result<User> {
    let rex = member_in(company, "Rex Requester", "rex@po-approvals.test", &[]).await?;
    audit::transaction(async || {
        let group = create!(Group {
            company_id: company.id,
            name: "Requesters",
            app: Some("purchase"),
            level: 9,
        })
        .await?;
        access::set_group_permissions(
            &group,
            &[
                Permission::PurchaseOrdersView,
                Permission::PurchaseOrdersCreate,
                Permission::PurchaseOrdersEdit,
            ],
        )
        .await?;
        group
            .users()
            .attach((&rex, joined!(GroupUser { company_id: company.id })))
            .await
    })
    .await?;
    Ok(rex)
}

impl Setup {
    /// A draft in Alpha by `by` with one line of 1 × `total`.
    async fn po(&self, by: &User, total: &str) -> PurchaseOrder {
        purchase_order(&self.s.alpha, &self.acme, by, vec![po_line(&self.bolt, "1", total)])
            .await
            .expect("a PO")
    }
}

fn page_url(order: &PurchaseOrder) -> String {
    format!("/alpha/purchase-orders/{}", order.id)
}

fn approval_url(code: &str, order: &PurchaseOrder) -> String {
    format!("/{code}/purchase-orders/{}/approval", order.id)
}

async fn reload(order: &PurchaseOrder) -> PurchaseOrder {
    PurchaseOrder::find_or_fail(order.id).await.expect("the PO")
}

async fn approval_of(order: &PurchaseOrder) -> Approval {
    Approval::find_or_fail(reload(order).await.approval_id.expect("an approval"))
        .await
        .expect("the approval")
}

/// The approval bar's props on the PO page, as `user` sees it.
async fn bar(app: &Application, user: &User, order: &PurchaseOrder) -> Value {
    let response = app.get(page_url(order)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("approval").cloned().unwrap_or(Value::Null)
}

/// The latest entry of `event` on the PO.
async fn entry(order: &PurchaseOrder, event: &str) -> app::models::AuditLog {
    entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await
        .expect("entries")
        .into_iter()
        .rev()
        .find(|entry| entry.event == event)
        .unwrap_or_else(|| panic!("no {event} entry"))
}

fn changed(entry: &app::models::AuditLog, field: &str) -> (Option<String>, Option<String>) {
    let change = entry
        .changes
        .0
        .iter()
        .find(|change| change.field == field)
        .unwrap_or_else(|| panic!("no {field} change in {}", entry.event));
    (change.old.clone(), change.new.clone())
}

/// Request approval as `user`, from the PO page.
async fn request(app: &Application, user: &User, order: &PurchaseOrder) {
    app.post(approval_url("alpha", order))
        .acting_as(user)
        .from(&page_url(order))
        .form([("note", "Urgent".to_owned())])
        .await
        .assert_redirect();
}

// --- Request approval and approve at once ------------------------------------------------------

#[laravel::test]
async fn request_approval_over_the_limit_waits_and_notifies_the_approvers(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = w.po(&w.dana, "60000").await;

    app.post(approval_url("alpha", &order))
        .acting_as(&w.dana)
        .from(&page_url(&order))
        .form([("note", "  Urgent  ".to_owned()), ("approver_id", String::new())])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .component("purchase-orders/Form")
        .flash(
            "toast",
            format!("Approval requested for {} from Ana Reyes.", order.number),
        );

    let order = reload(&order).await;
    assert_eq!(order.state, PoState::ToApprove);
    let approval = approval_of(&order).await;
    assert_eq!(approval.state, ApprovalState::Open);
    assert_eq!(approval.requested_by, Some(w.dana.id));
    assert_eq!(approval.request_note.as_deref(), Some("Urgent"));
    assert_eq!(approval.amount, "60000".parse::<Decimal>().expect("amount"));

    let to_ana = notifications_of(&w.ana).await?;
    assert_eq!(to_ana.len(), 1);
    assert_eq!(to_ana[0].kind, NotificationKind::ApprovalRequested);
    assert!(notifications_of(&w.dana).await?.is_empty());
    assert!(notifications_of(&w.bea).await?.is_empty());

    let requested = entry(&order, "po.approval_requested").await;
    assert_eq!(requested.user_id, Some(w.dana.id));
    assert_eq!(changed(&requested, "Note").1.as_deref(), Some("Urgent"));

    // The bar: ana may decide, dana (the requester) may withdraw and reads her own reasons.
    let for_ana = bar(&app, &w.ana, &order).await;
    assert_eq!(for_ana["canDecide"], true);
    assert_eq!(for_ana["approval"]["state"], "open");
    assert_eq!(for_ana["approval"]["requestedBy"], "Dana Lim");
    let for_dana = bar(&app, &w.dana, &order).await;
    assert_eq!(for_dana["canDecide"], false);
    assert_eq!(for_dana["canWithdraw"], true);
    assert_eq!(for_dana["requestedByMe"], true);
    let reasons: Vec<&str> = for_dana["approval"]["reasons"]
        .as_array()
        .expect("reasons")
        .iter()
        .map(|reason| reason["text"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(reasons, ["Over your limit of 50,000.00", "Your own purchase order"]);

    Ok(())
}

#[laravel::test]
async fn approve_at_once_within_the_limit(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let anas = w.po(&w.ana, "10000").await;

    // Before: the bar offers Approve, not Request approval.
    let before = bar(&app, &w.dana, &anas).await;
    assert_eq!(before["canApprove"], true);
    assert_eq!(before["canRequest"], false);

    app.post(approval_url("alpha", &anas))
        .acting_as(&w.dana)
        .from(&page_url(&anas))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", format!("Purchase order {} approved.", anas.number));

    let anas = reload(&anas).await;
    assert_eq!(anas.state, PoState::Approved);
    assert!(anas.approved_at.is_some());
    let approval = approval_of(&anas).await;
    assert_eq!(approval.state, ApprovalState::Approved);
    assert_eq!(approval.decided_by, Some(w.dana.id));
    assert_eq!(entry(&anas, "po.approved").await.user_id, Some(w.dana.id));

    let after = bar(&app, &w.ana, &anas).await;
    assert_eq!(after["approval"]["state"], "approved");
    assert_eq!(after["approval"]["decidedBy"], "Dana Lim");

    Ok(())
}

#[laravel::test]
async fn a_new_po_page_has_no_approval_bar(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let response = app.get("/alpha/purchase-orders/create").acting_as(&w.dana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("approval"), Some(&Value::Null));

    Ok(())
}

// --- Approve, refuse, withdraw ----------------------------------------------------------------

#[laravel::test]
async fn approving_a_waiting_po_notifies_the_requester(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = w.po(&w.dana, "60000").await;
    request(&app, &w.dana, &order).await;

    app.put(approval_url("alpha", &order))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .form([("decision", "approve".to_owned())])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", format!("Purchase order {} approved.", order.number));

    let order = reload(&order).await;
    assert_eq!(order.state, PoState::Approved);
    assert_eq!(approval_of(&order).await.decided_by, Some(w.ana.id));
    assert_eq!(entry(&order, "po.approved").await.user_id, Some(w.ana.id));
    // Ana's request notification is settled; Dana hears the decision.
    assert!(notifications_of(&w.ana).await?.iter().all(|n| n.read_at.is_some()));
    let to_dana = notifications_of(&w.dana).await?;
    assert_eq!(to_dana.len(), 1);
    assert_eq!(to_dana[0].kind, NotificationKind::ApprovalDecided);

    Ok(())
}

#[laravel::test]
async fn refusing_needs_a_reason_and_shows_it_on_the_draft(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = w.po(&w.dana, "60000").await;
    request(&app, &w.dana, &order).await;

    app.put(approval_url("alpha", &order))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .form([("decision", "refuse".to_owned()), ("decision_note", "   ".to_owned())])
        .await
        .assert_invalid_in("approval", &["decision_note"]);
    assert_eq!(reload(&order).await.state, PoState::ToApprove);

    app.put(approval_url("alpha", &order))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .form([
            ("decision", "refuse".to_owned()),
            ("decision_note", "Price too high".to_owned()),
        ])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", format!("Purchase order {} refused.", order.number));

    let order = reload(&order).await;
    assert_eq!(order.state, PoState::Draft);
    let refused = entry(&order, "po.refused").await;
    assert_eq!(refused.user_id, Some(w.ana.id));
    assert_eq!(changed(&refused, "Reason").1.as_deref(), Some("Price too high"));

    let for_dana = bar(&app, &w.dana, &order).await;
    assert_eq!(for_dana["approval"]["state"], "refused");
    assert_eq!(for_dana["approval"]["decisionNote"], "Price too high");
    assert_eq!(for_dana["canRequest"], true);

    // A decision that isn't approve or refuse never reaches the engine.
    app.put(approval_url("alpha", &order))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .form([("decision", "maybe".to_owned())])
        .await
        .assert_invalid_in("approval", &["decision"]);

    Ok(())
}

#[laravel::test]
async fn the_requester_withdraws_and_the_po_is_a_plain_draft(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = w.po(&w.dana, "60000").await;
    request(&app, &w.dana, &order).await;

    app.delete(approval_url("alpha", &order))
        .acting_as(&w.dana)
        .from(&page_url(&order))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", format!("Approval request for {} withdrawn.", order.number));

    let order = reload(&order).await;
    assert_eq!(order.state, PoState::Draft);
    assert_eq!(approval_of(&order).await.state, ApprovalState::Withdrawn);
    assert_eq!(entry(&order, "po.approval_withdrawn").await.user_id, Some(w.dana.id));
    assert!(notifications_of(&w.ana).await?.iter().all(|n| n.read_at.is_some()));
    let for_dana = bar(&app, &w.dana, &order).await;
    assert_eq!(for_dana["approval"]["state"], "withdrawn");
    assert_eq!(for_dana["canRequest"], true);

    Ok(())
}

#[laravel::test]
async fn each_step_refuses_a_po_that_isnt_where_it_applies(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.po(&w.dana, "100").await;
    let empty = purchase_order(&w.s.alpha, &w.acme, &w.ana, Vec::new()).await?;

    // Approve at once or request on a PO with no lines: "Add a line first."
    app.post(approval_url("alpha", &empty))
        .acting_as(&w.ana)
        .from(&page_url(&empty))
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&empty).await.state, PoState::Draft);
    // Deciding or withdrawing a draft: nothing is waiting.
    app.put(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .from(&page_url(&draft))
        .form([("decision", "approve".to_owned())])
        .await
        .assert_invalid_in("approval", &["approval"]);
    app.delete(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .from(&page_url(&draft))
        .await
        .assert_invalid_in("approval", &["approval"]);
    // Asking again once approved.
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .from(&page_url(&draft))
        .await
        .assert_redirect();
    assert_eq!(reload(&draft).await.state, PoState::Approved);
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .from(&page_url(&draft))
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&draft).await.state, PoState::Approved);

    // A chosen approver who can't approve it is a field error of its own.
    let big = w.po(&w.dana, "60000").await;
    app.post(approval_url("alpha", &big))
        .acting_as(&w.dana)
        .from(&page_url(&big))
        .form([("approver_id", w.vic.id.to_string())])
        .await
        .assert_invalid_in("approval", &["approver_id"]);
    assert_eq!(reload(&big).await.state, PoState::Draft);

    Ok(())
}

// --- Isolation, permissions, throttle --------------------------------------------------------

#[laravel::test]
async fn another_companys_po_is_out_of_reach(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let beta_po = purchase_order(&w.s.beta, &w.acme, &w.bea, vec![po_line(&w.bolt, "1", "60000")]).await?;

    // Through Alpha's URL the PO isn't Alpha's: 404.
    for response in [
        app.post(approval_url("alpha", &beta_po)).acting_as(&w.ana).await,
        app.put(approval_url("alpha", &beta_po))
            .acting_as(&w.ana)
            .form([("decision", "approve".to_owned())])
            .await,
        app.delete(approval_url("alpha", &beta_po)).acting_as(&w.ana).await,
        app.post(format!("/alpha/purchase-orders/{}/draft", beta_po.id))
            .acting_as(&w.ana)
            .await,
    ] {
        assert_eq!(response.status().as_u16(), 404, "{}", response.text());
    }
    // Through Beta's URL Ana isn't a member.
    for response in [
        app.post(approval_url("beta", &beta_po)).acting_as(&w.ana).await,
        app.delete(approval_url("beta", &beta_po)).acting_as(&w.ana).await,
        app.post(format!("/beta/purchase-orders/{}/draft", beta_po.id))
            .acting_as(&w.ana)
            .await,
    ] {
        let status = response.status().as_u16();
        assert!(status == 403 || status == 404, "got {status}");
    }
    assert_eq!(reload(&beta_po).await.state, PoState::Draft);
    assert!(beta_po.approval_id.is_none());
    assert!(
        Approval::query()
            .filter(Approval::company_id.eq(w.s.beta.id))
            .get()
            .await?
            .is_empty()
    );

    Ok(())
}

#[laravel::test]
async fn a_viewer_can_take_no_step(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.po(&w.dana, "100").await;
    let waiting = w.po(&w.dana, "60000").await;
    request(&app, &w.dana, &waiting).await;

    app.post(approval_url("alpha", &draft))
        .acting_as(&w.vic)
        .await
        .assert_forbidden();
    app.put(approval_url("alpha", &waiting))
        .acting_as(&w.vic)
        .form([("decision", "approve".to_owned())])
        .await
        .assert_forbidden();
    app.delete(approval_url("alpha", &waiting))
        .acting_as(&w.vic)
        .await
        .assert_forbidden();
    assert_eq!(reload(&draft).await.state, PoState::Draft);
    assert_eq!(reload(&waiting).await.state, PoState::ToApprove);

    let seen = bar(&app, &w.vic, &waiting).await;
    assert_eq!(seen["canDecide"], false);
    assert_eq!(seen["canWithdraw"], false);

    Ok(())
}

#[laravel::test]
async fn a_member_without_view_is_refused_before_the_form_is_read(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let outsider = member_in(&w.s.alpha, "Otto Outsider", "otto@po-approvals.test", &[]).await?;
    let draft = w.po(&w.dana, "100").await;

    app.post(approval_url("alpha", &draft))
        .acting_as(&outsider)
        .await
        .assert_forbidden();
    app.put(approval_url("alpha", &draft))
        .acting_as(&outsider)
        .form([("decision", "nonsense".to_owned())])
        .await
        .assert_forbidden();
    app.delete(approval_url("alpha", &draft))
        .acting_as(&outsider)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn deciding_needs_a_covering_limit_and_not_your_own(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    // Ana's 60,000.00 PO is over Dana's limit; Dana's own PO isn't hers to decide.
    let anas = w.po(&w.ana, "60000").await;
    let dana2 = member_in(&w.s.alpha, "Dee Second", "dee@po-approvals.test", &["purchase_user"]).await?;
    request(&app, &dana2, &anas).await;
    app.put(approval_url("alpha", &anas))
        .acting_as(&w.dana)
        .form([("decision", "approve".to_owned())])
        .await
        .assert_forbidden();
    app.put(approval_url("alpha", &anas))
        .acting_as(&w.dana)
        .form([("decision", "refuse".to_owned()), ("decision_note", "No".to_owned())])
        .await
        .assert_forbidden();
    assert_eq!(reload(&anas).await.state, PoState::ToApprove);

    // Withdrawing someone else's request needs `purchase-orders:edit`: a Purchase: User has it.
    app.delete(approval_url("alpha", &anas))
        .acting_as(&w.dana)
        .from(&page_url(&anas))
        .await
        .assert_redirect();
    assert_eq!(reload(&anas).await.state, PoState::Draft);

    Ok(())
}

#[laravel::test]
async fn the_thirty_first_step_in_a_minute_is_refused(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let empty = purchase_order(&w.s.alpha, &w.acme, &w.ana, Vec::new()).await?;

    app.freeze_time();
    for _ in 0..30 {
        app.post(approval_url("alpha", &empty))
            .acting_as(&w.ana)
            .from(&page_url(&empty))
            .await
            .assert_invalid_in("approval", &["approval"]);
    }
    app.delete(approval_url("alpha", &empty))
        .acting_as(&w.ana)
        .from(&page_url(&empty))
        .await
        .assert_status(429);
    // Another user has their own count.
    app.post(approval_url("alpha", &empty))
        .acting_as(&w.dana)
        .from(&page_url(&empty))
        .await
        .assert_invalid_in("approval", &["approval"]);

    Ok(())
}

// --- Back to draft ---------------------------------------------------------------------------

#[laravel::test]
async fn back_to_draft_clears_the_approval_and_needs_approving_again(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = w.po(&w.dana, "60000").await;
    request(&app, &w.dana, &order).await;
    app.put(approval_url("alpha", &order))
        .acting_as(&w.ana)
        .form([("decision", "approve".to_owned())])
        .await
        .assert_redirect();
    let approved = reload(&order).await;
    let old_approval = approved.approval_id.expect("an approval");

    app.post(format!("/alpha/purchase-orders/{}/draft", order.id))
        .acting_as(&w.dana)
        .from(&page_url(&order))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", format!("Purchase order {} set back to draft.", order.number));

    let draft = reload(&order).await;
    assert_eq!(draft.state, PoState::Draft);
    assert!(draft.approved_at.is_none());
    assert!(draft.approval_id.is_none());
    // The approval itself stays, as decided.
    assert_eq!(
        Approval::find_or_fail(old_approval).await?.state,
        ApprovalState::Approved
    );
    let reset = entry(&draft, "po.reset_to_draft").await;
    assert_eq!(reset.user_id, Some(w.dana.id));
    assert_eq!(changed(&reset, "State").1.as_deref(), Some("Draft"));

    // The bar shows no approval; Dana must ask again (her own, over her limit).
    let for_dana = bar(&app, &w.dana, &draft).await;
    assert_eq!(for_dana["approval"], Value::Null);
    assert_eq!(for_dana["canApprove"], false);
    assert_eq!(for_dana["canRequest"], true);
    request(&app, &w.dana, &draft).await;
    let again = reload(&draft).await;
    assert_eq!(again.state, PoState::ToApprove);
    assert_ne!(again.approval_id, Some(old_approval));

    Ok(())
}

#[laravel::test]
async fn back_to_draft_only_from_approved_with_nothing_received(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.po(&w.dana, "100").await;
    let url = |order: &PurchaseOrder| format!("/alpha/purchase-orders/{}/draft", order.id);

    // A draft, a waiting PO and a cancelled one are refused.
    app.post(url(&draft))
        .acting_as(&w.ana)
        .json(json!({}))
        .await
        .assert_invalid(&["state"]);
    let waiting = w.po(&w.dana, "60000").await;
    request(&app, &w.dana, &waiting).await;
    app.post(url(&waiting))
        .acting_as(&w.ana)
        .json(json!({}))
        .await
        .assert_invalid(&["state"]);
    assert_eq!(reload(&waiting).await.state, PoState::ToApprove);

    // An approved PO with a received quantity is refused (receiving comes in Sprint 15).
    let received = w.po(&w.ana, "100").await;
    app.post(approval_url("alpha", &received))
        .acting_as(&w.ana)
        .await
        .assert_redirect();
    let mut line = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(received.id))
        .first_or_fail()
        .await?;
    audit::transaction(async || {
        update!(line {
            received_quantity: Decimal::from(1)
        })
        .await
    })
    .await?;
    app.post(url(&received))
        .acting_as(&w.ana)
        .json(json!({}))
        .await
        .assert_invalid(&["state"]);
    assert_eq!(reload(&received).await.state, PoState::Approved);

    // Without `purchase-orders:edit`: 403.
    let approved = w.po(&w.ana, "100").await;
    app.post(approval_url("alpha", &approved))
        .acting_as(&w.ana)
        .await
        .assert_redirect();
    app.post(url(&approved)).acting_as(&w.vic).await.assert_forbidden();
    assert_eq!(reload(&approved).await.state, PoState::Approved);

    Ok(())
}

// --- Cancel from To approve -------------------------------------------------------------------

#[laravel::test]
async fn cancelling_a_waiting_po_closes_its_request(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = w.po(&w.dana, "60000").await;
    request(&app, &w.dana, &order).await;
    let request_id = approval_of(&order).await.id;

    app.post(format!("/alpha/purchase-orders/{}/cancellation", order.id))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .form([("reason", "Ordered twice".to_owned())])
        .await
        .assert_redirect();

    let cancelled = reload(&order).await;
    assert_eq!(cancelled.state, PoState::Cancelled);
    let closed = Approval::find_or_fail(request_id).await?;
    assert_eq!(closed.state, ApprovalState::Withdrawn);
    assert_eq!(closed.decided_by, Some(w.ana.id));
    assert!(notifications_of(&w.ana).await?.iter().all(|n| n.read_at.is_some()));
    let entry = entry(&cancelled, "po.cancelled").await;
    assert_eq!(entry.user_id, Some(w.ana.id));
    assert_eq!(changed(&entry, "Approval request").1.as_deref(), Some("Withdrawn"));
    assert_eq!(changed(&entry, "State").1.as_deref(), Some("Cancelled"));

    // The old request can no longer approve, refuse or withdraw it.
    app.put(approval_url("alpha", &order))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .form([("decision", "approve".to_owned())])
        .await
        .assert_invalid_in("approval", &["approval"]);
    app.delete(approval_url("alpha", &order))
        .acting_as(&w.dana)
        .from(&page_url(&order))
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&order).await.state, PoState::Cancelled);
    assert_eq!(bar(&app, &w.ana, &order).await["canDecide"], false);

    Ok(())
}

// --- Waiting for me --------------------------------------------------------------------------

#[laravel::test]
async fn waiting_for_me_lists_what_the_user_could_decide(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let rex = requester(&w.s.alpha).await?;
    let small = w.po(&rex, "40000").await;
    let big = w.po(&rex, "60000").await;
    let danas = w.po(&w.dana, "60000").await;
    let draft = w.po(&rex, "100").await;
    for order in [&small, &big] {
        request(&app, &rex, order).await;
    }
    request(&app, &w.dana, &danas).await;
    // A waiting Beta PO never shows in Alpha.
    let bea2 = member_in(&w.s.beta, "Bo Beta", "bo@po-approvals.test", &["purchase_user"]).await?;
    let beta_po = purchase_order(&w.s.beta, &w.acme, &bea2, vec![po_line(&w.bolt, "1", "999999")]).await?;
    app.post(approval_url("beta", &beta_po))
        .acting_as(&bea2)
        .await
        .assert_redirect();
    assert_eq!(reload(&beta_po).await.state, PoState::ToApprove);

    let listed = async |user: &User, url: &str| -> Vec<String> {
        let response = app.get(url).acting_as(user).await;
        let page = response.assert_ok().assert_inertia();
        let mut numbers: Vec<String> = page
            .prop("purchaseOrders.data")
            .expect("rows")
            .as_array()
            .expect("a list")
            .iter()
            .map(|row| row["number"].as_str().unwrap_or_default().to_owned())
            .collect();
        numbers.sort();
        numbers
    };
    let numbers = |orders: &[&PurchaseOrder]| {
        let mut numbers: Vec<String> = orders.iter().map(|order| order.number.clone()).collect();
        numbers.sort();
        numbers
    };
    let url = "/alpha/purchase-orders?waiting_for_me=1";

    // Dana: only Ana's small one (the big one is over her limit, her own isn't hers to decide).
    assert_eq!(listed(&w.dana, url).await, numbers(&[&small]));
    // Ana: everything waiting in Alpha (no limit, approve-own), never the draft or Beta's.
    assert_eq!(listed(&w.ana, url).await, numbers(&[&small, &big, &danas]));
    assert!(!listed(&w.ana, url).await.contains(&draft.number));
    // A viewer: nothing.
    assert!(listed(&w.vic, url).await.is_empty());
    // With other filters it narrows further.
    assert_eq!(
        listed(&w.ana, "/alpha/purchase-orders?waiting_for_me=1&sort=total").await,
        numbers(&[&small, &big, &danas])
    );
    assert!(
        listed(&w.ana, "/alpha/purchase-orders?waiting_for_me=1&state=draft")
            .await
            .is_empty()
    );
    // Bea in Beta sees Beta's.
    assert_eq!(
        listed(&w.bea, "/beta/purchase-orders?waiting_for_me=1").await,
        numbers(&[&beta_po])
    );

    // The filter's chip and the export's history name it; without a viewer it matches nothing.
    let query: purchase_order_list::PurchaseOrderListQuery =
        serde_json::from_value(json!({ "waiting_for_me": "1" })).expect("a query");
    assert_eq!(
        purchase_order_list::describe(&w.s.alpha, &query).await?,
        "Waiting for me"
    );
    let sheet = app::http::handlers::purchase_order_exports::sheet(&w.s.alpha, &query).await?;
    assert!(sheet.rows.is_empty());
    let waiting = purchase_order_list::waiting_for_me(&w.dana, &w.s.alpha, &query).await?;
    let sheet = app::http::handlers::purchase_order_exports::sheet_of(&w.s.alpha, &query, waiting).await?;
    assert_eq!(sheet.rows.len(), 1);

    Ok(())
}
