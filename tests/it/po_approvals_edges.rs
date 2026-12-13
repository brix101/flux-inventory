//! Sprint 14 slice 7, PO approvals on the page, tried from the edges (tester): every verb on
//! another company's PO, Waiting for me and its export never holding Beta's, one user per
//! permission case (view only, edit without approve, approve without view or edit, approve-own,
//! the last line editor, a super admin), state rules over HTTP, one history entry per step and
//! none for a refused one, notifications, the shared throttle, the `approval` error bag for each
//! verb, Waiting for me with Group by and the arrows, and crafted bodies (422, never 500).

use crate::support::{
    TwoCompanies, entries, group, join, member_in, notifications_of, po_line, product, purchase_order,
    set_approval_limit, set_po_state, supplier, two_companies,
};
use app::access::{self, Permission};
use app::approvals::Approvable;
use app::audit;
use app::http::handlers::purchase_order_exports;
use app::models::{
    Approval, ApprovalState, AuditLog, Company, Group, Notification, NotificationKind, Partner, PoState, Product,
    PurchaseOrder, PurchaseOrderLine, User,
};
use app::purchase_order_list::{self, PurchaseOrderListQuery};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// Alpha: Purchase: User approves up to 50,000.00 (dana), Purchase: Manager has no limit and
/// approve-own (ana), Rex may create and edit but not approve, Vic is a Viewer. Beta: Bea manages
/// purchasing, Bo is a Purchase: User there (no approve in Beta). Acme Supply, a Hex bolt M8 and
/// a Flat washer.
struct World {
    s: TwoCompanies,
    ana: User,
    dana: User,
    rex: User,
    vic: User,
    bea: User,
    bo: User,
    acme: Partner,
    bolt: Product,
    washer: Product,
}

async fn world() -> laravel::Result<World> {
    let s = two_companies().await?;
    let users = group(&s.alpha, "purchase_user").await?;
    let mut permissions: Vec<Permission> = access::permissions_given_by(s.alpha.id, &[users.id])
        .await?
        .into_iter()
        .collect();
    permissions.push(Permission::PurchaseOrdersApprove);
    audit::transaction(async || access::set_group_permissions(&users, &permissions).await).await?;
    set_approval_limit(&s.alpha, "purchase_user", Some("50000")).await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@poedges.test", &["purchase_manager"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@poedges.test", &["purchase_user"]).await?;
    let rex = custom_member(
        &s.alpha,
        "Requesters",
        &[
            Permission::PurchaseOrdersView,
            Permission::PurchaseOrdersCreate,
            Permission::PurchaseOrdersEdit,
        ],
        None,
        "Rex Requester",
        "rex@poedges.test",
    )
    .await?;
    let vic = member_in(&s.alpha, "Vic Viewer", "vic@poedges.test", &["viewer"]).await?;
    let bea = member_in(&s.beta, "Bea Boss", "bea@poedges.test", &["purchase_manager"]).await?;
    let bo = member_in(&s.beta, "Bo Beta", "bo@poedges.test", &["purchase_user"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let washer = product(&s.alpha, "Flat washer", "WASH-8").await?;
    Ok(World {
        s,
        ana,
        dana,
        rex,
        vic,
        bea,
        bo,
        acme,
        bolt,
        washer,
    })
}

/// A new member of `company` in a group of their own holding exactly `permissions` (and `limit`).
async fn custom_member(
    company: &Company,
    group_name: &str,
    permissions: &[Permission],
    limit: Option<&str>,
    name: &str,
    email: &str,
) -> laravel::Result<User> {
    let user = member_in(company, name, email, &[]).await?;
    audit::transaction(async || {
        let group = create!(Group {
            company_id: company.id,
            name: group_name,
            app: Some("purchase"),
            level: 9,
            po_approval_limit: limit.map(d),
        })
        .await?;
        access::set_group_permissions(&group, permissions).await?;
        access::add_to_group(&group, &user).await
    })
    .await?;
    Ok(user)
}

async fn super_admin(name: &str, email: &str) -> laravel::Result<User> {
    create!(User::factory() { name: name, email: email, is_super_admin: true }).await
}

impl World {
    /// A draft in Alpha by `by` with one line of 1 × `total`.
    async fn po(&self, by: &User, total: &str) -> PurchaseOrder {
        purchase_order(&self.s.alpha, &self.acme, by, vec![po_line(&self.bolt, "1", total)])
            .await
            .expect("a PO")
    }

    /// A draft in Alpha by `by` with a bolt line and a washer line.
    async fn two_line_po(&self, by: &User) -> PurchaseOrder {
        purchase_order(
            &self.s.alpha,
            &self.acme,
            by,
            vec![po_line(&self.bolt, "1", "4000"), po_line(&self.washer, "2", "500")],
        )
        .await
        .expect("a PO")
    }

    /// A Beta draft by Bo, already waiting for approval (asked through Beta's own URL).
    async fn waiting_beta_po(&self, app: &Application, total: &str) -> PurchaseOrder {
        let order = purchase_order(
            &self.s.beta,
            &self.acme,
            &self.bo,
            vec![po_line(&self.bolt, "1", total)],
        )
        .await
        .expect("a Beta PO");
        app.post(approval_url("beta", &order))
            .acting_as(&self.bo)
            .from(&format!("/beta/purchase-orders/{}", order.id))
            .form([version(&order).await])
            .await
            .assert_redirect();
        assert_eq!(reload(&order).await.state, PoState::ToApprove);
        order
    }
}

fn page_url(order: &PurchaseOrder) -> String {
    format!("/alpha/purchase-orders/{}", order.id)
}

fn approval_url(code: &str, order: &PurchaseOrder) -> String {
    format!("/{code}/purchase-orders/{}/approval", order.id)
}

fn draft_url(order: &PurchaseOrder) -> String {
    format!("/alpha/purchase-orders/{}/draft", order.id)
}

/// What the PO page sends with Approve or Request approval: the approval bar's version of the PO.
async fn version(order: &PurchaseOrder) -> (&'static str, String) {
    ("version", Approvable::version(&reload(order).await))
}

/// What the PO page sends with Approve, Refuse or Withdraw: the open request it showed (0: none).
async fn seen(order: &PurchaseOrder) -> (&'static str, String) {
    ("approval_id", reload(order).await.approval_id.unwrap_or(0).to_string())
}

/// A JSON body with what the page showed added (`approval_id` as a number).
fn with(mut body: Value, (key, value): (&'static str, String)) -> Value {
    body[key] = match value.parse::<i64>() {
        Ok(id) if key == "approval_id" => json!(id),
        _ => json!(value),
    };
    body
}

async fn reload(order: &PurchaseOrder) -> PurchaseOrder {
    PurchaseOrder::find_or_fail(order.id).await.expect("the PO")
}

async fn approval_of(order: &PurchaseOrder) -> Approval {
    Approval::find_or_fail(reload(order).await.approval_id.expect("an approval"))
        .await
        .expect("the approval")
}

/// Approvals, notifications and audit entries written so far: a refused step changes none.
async fn written() -> (u64, u64, u64) {
    (
        Approval::query().count().await.expect("approvals"),
        Notification::query().count().await.expect("notifications"),
        AuditLog::query().count().await.expect("entries"),
    )
}

async fn po_entries(order: &PurchaseOrder) -> Vec<AuditLog> {
    entries(PurchaseOrder::RECORD_TYPE, order.id).await.expect("entries")
}

fn changes(entry: &AuditLog) -> Vec<(String, Option<String>, Option<String>)> {
    entry
        .changes
        .0
        .iter()
        .map(|change| (change.field.clone(), change.old.clone(), change.new.clone()))
        .collect()
}

/// Request approval (or approve at once) as `user` from the PO page.
async fn submit(app: &Application, user: &User, order: &PurchaseOrder) {
    app.post(approval_url("alpha", order))
        .acting_as(user)
        .from(&page_url(order))
        .form([version(order).await])
        .await
        .assert_redirect();
}

async fn decide(app: &Application, user: &User, order: &PurchaseOrder, decision: &str) -> TestResponse {
    app.put(approval_url("alpha", order))
        .acting_as(user)
        .from(&page_url(order))
        .form([
            seen(order).await,
            ("decision", decision.to_owned()),
            ("decision_note", "Price too high".to_owned()),
        ])
        .await
}

/// The PO's form as its page sends it, lines in `order` (indexes into the saved lines).
async fn saved_form(order: &PurchaseOrder, positions: &[usize], price_of_first: Option<&str>) -> Value {
    let lines: Vec<PurchaseOrderLine> = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(order.id))
        .order_by(PurchaseOrderLine::position)
        .get()
        .await
        .expect("lines");
    let sent: Vec<Value> = positions
        .iter()
        .enumerate()
        .map(|(index, &at)| {
            let line = &lines[at];
            let price = match (index, price_of_first) {
                (0, Some(price)) => price.to_owned(),
                _ => line.unit_price.to_string(),
            };
            json!({
                "id": line.id,
                "product_id": line.product_id,
                "quantity": line.quantity.to_string(),
                "unit_id": line.unit_id,
                "unit_price": price,
            })
        })
        .collect();
    let order = reload(order).await;
    json!({
        "supplier_id": order.supplier_id,
        "expected_date": order.expected_date.map(|date| date.to_string()),
        "notes": order.notes,
        "lines": sent,
    })
}

async fn listed(app: &Application, user: &User, url: &str) -> Vec<String> {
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
}

fn numbers(orders: &[&PurchaseOrder]) -> Vec<String> {
    let mut numbers: Vec<String> = orders.iter().map(|order| order.number.clone()).collect();
    numbers.sort();
    numbers
}

fn query(value: Value) -> PurchaseOrderListQuery {
    serde_json::from_value(value).expect("a query")
}

// --- Isolation ---------------------------------------------------------------------------------

#[laravel::test]
async fn every_verb_on_betas_po_through_alpha_is_404_and_writes_nothing(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let waiting = w.waiting_beta_po(&app, "60000").await;
    let approved = purchase_order(&w.s.beta, &w.acme, &w.bea, vec![po_line(&w.bolt, "1", "10")]).await?;
    app.post(approval_url("beta", &approved))
        .acting_as(&w.bea)
        .form([version(&approved).await])
        .await
        .assert_redirect();
    assert_eq!(reload(&approved).await.state, PoState::Approved);
    // Ana is in both companies: a member of Beta with no purchasing rights there.
    join(&w.s.beta, &w.ana).await?;
    let before = written().await;

    for order in [&waiting, &approved] {
        let alpha = |path: &str| format!("/alpha/purchase-orders/{}/{path}", order.id);
        for response in [
            app.post(alpha("approval")).acting_as(&w.ana).await,
            app.put(alpha("approval"))
                .acting_as(&w.ana)
                .form([("decision", "approve".to_owned())])
                .await,
            app.put(alpha("approval"))
                .acting_as(&w.ana)
                .form([("decision", "refuse".to_owned()), ("decision_note", "No".to_owned())])
                .await,
            app.delete(alpha("approval")).acting_as(&w.ana).await,
            app.post(alpha("draft")).acting_as(&w.ana).await,
            app.post(alpha("cancellation")).acting_as(&w.ana).await,
        ] {
            assert_eq!(response.status().as_u16(), 404, "{}", response.text());
        }
        // Through Beta's own URL Ana holds nothing there, so every step is refused.
        let beta = |path: &str| format!("/beta/purchase-orders/{}/{path}", order.id);
        for response in [
            app.post(beta("approval")).acting_as(&w.ana).await,
            app.put(beta("approval"))
                .acting_as(&w.ana)
                .form([("decision", "approve".to_owned())])
                .await,
            app.delete(beta("approval")).acting_as(&w.ana).await,
            app.post(beta("draft")).acting_as(&w.ana).await,
        ] {
            assert_eq!(response.status().as_u16(), 403, "{}", response.text());
        }
    }

    assert_eq!(written().await, before);
    assert_eq!(reload(&waiting).await.state, PoState::ToApprove);
    assert_eq!(reload(&approved).await.state, PoState::Approved);

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_reaches_no_beta_step(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let waiting = w.waiting_beta_po(&app, "60000").await;
    let before = written().await;

    for response in [
        app.post(approval_url("beta", &waiting))
            .acting_as(&w.dana)
            .form([version(&waiting).await])
            .await,
        app.put(approval_url("beta", &waiting))
            .acting_as(&w.dana)
            .form([seen(&waiting).await, ("decision", "approve".to_owned())])
            .await,
        app.delete(approval_url("beta", &waiting))
            .acting_as(&w.dana)
            .form([seen(&waiting).await])
            .await,
        app.post(format!("/beta/purchase-orders/{}/draft", waiting.id))
            .acting_as(&w.dana)
            .await,
    ] {
        let status = response.status().as_u16();
        assert!(status == 403 || status == 404, "got {status}");
    }
    assert_eq!(written().await, before);

    Ok(())
}

#[laravel::test]
async fn waiting_for_me_and_its_export_never_hold_betas_requests(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // Ana manages purchasing in Beta too, so Beta's request is hers to decide there.
    join(&w.s.beta, &w.ana).await?;
    crate::support::put_in_groups(&w.s.beta, &w.ana, &["purchase_manager"]).await?;
    let beta_po = w.waiting_beta_po(&app, "60000").await;
    let alpha_po = w.po(&w.rex, "60000").await;
    submit(&app, &w.rex, &alpha_po).await;

    let url = "/alpha/purchase-orders?waiting_for_me=1";
    assert_eq!(listed(&app, &w.ana, url).await, numbers(&[&alpha_po]));
    assert_eq!(
        listed(&app, &w.ana, "/beta/purchase-orders?waiting_for_me=1").await,
        numbers(&[&beta_po])
    );
    // Grouped, the counts are Alpha's too.
    let response = app
        .get("/alpha/purchase-orders?waiting_for_me=1&group_by=supplier")
        .acting_as(&w.ana)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("groups").cloned(),
        Some(json!([{ "key": w.acme.id.to_string(), "label": "Acme Supply", "count": 1 }]))
    );

    // The export: the same rows, and the file is Alpha's.
    let filters = query(json!({ "waiting_for_me": "1" }));
    let waiting = purchase_order_list::waiting_for_me(&w.ana, &w.s.alpha, &filters).await?;
    let sheet = purchase_order_exports::sheet(&w.s.alpha, &filters, waiting).await?;
    assert_eq!(sheet.rows.len(), 1);

    Ok(())
}

// --- Permissions, one user per case -------------------------------------------------------------

#[laravel::test]
async fn edit_without_approve_always_requests_and_never_decides(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // Within anyone's limit, but Rex can't approve at all: it waits.
    let small = w.po(&w.rex, "100").await;
    submit(&app, &w.rex, &small).await;
    let small = reload(&small).await;
    assert_eq!(small.state, PoState::ToApprove);
    let reasons: Vec<String> = approval_of(&small)
        .await
        .reasons
        .0
        .iter()
        .map(|reason| reason.code.clone())
        .collect();
    assert!(reasons.contains(&"no_permission".to_owned()), "{reasons:?}");

    // Someone else's waiting PO: Rex may withdraw (edit) but not decide.
    let anas = w.po(&w.ana, "60000").await;
    let dee = member_in(&w.s.alpha, "Dee Second", "dee@poedges.test", &["purchase_user"]).await?;
    submit(&app, &dee, &anas).await;
    let before = written().await;
    decide(&app, &w.rex, &anas, "approve").await.assert_forbidden();
    decide(&app, &w.rex, &anas, "refuse").await.assert_forbidden();
    assert_eq!(written().await, before);
    app.delete(approval_url("alpha", &anas))
        .acting_as(&w.rex)
        .from(&page_url(&anas))
        .form([seen(&anas).await])
        .await
        .assert_redirect();
    assert_eq!(reload(&anas).await.state, PoState::Draft);
    assert_eq!(approval_of(&anas).await.decided_by, Some(w.rex.id));

    Ok(())
}

#[laravel::test]
async fn approve_without_view_is_refused_for_every_verb(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let blind = custom_member(
        &w.s.alpha,
        "Blind approvers",
        &[Permission::PurchaseOrdersApprove, Permission::PurchaseOrdersEdit],
        None,
        "Bli Nd",
        "blind@poedges.test",
    )
    .await?;
    let draft = w.po(&w.rex, "100").await;
    let waiting = w.po(&w.rex, "60000").await;
    submit(&app, &w.rex, &waiting).await;
    // Never notified: no view.
    assert!(notifications_of(&blind).await?.is_empty());
    let before = written().await;

    app.post(approval_url("alpha", &draft))
        .acting_as(&blind)
        .form([version(&draft).await])
        .await
        .assert_forbidden();
    app.put(approval_url("alpha", &waiting))
        .acting_as(&blind)
        .form([seen(&waiting).await, ("decision", "approve".to_owned())])
        .await
        .assert_forbidden();
    app.delete(approval_url("alpha", &waiting))
        .acting_as(&blind)
        .form([seen(&waiting).await])
        .await
        .assert_forbidden();
    assert_eq!(written().await, before);
    assert_eq!(reload(&draft).await.state, PoState::Draft);
    assert_eq!(reload(&waiting).await.state, PoState::ToApprove);

    Ok(())
}

#[laravel::test]
async fn approve_without_edit_decides_but_cannot_request_or_withdraw_anothers(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let judge = custom_member(
        &w.s.alpha,
        "Approvers only",
        &[Permission::PurchaseOrdersView, Permission::PurchaseOrdersApprove],
        Some("50000"),
        "Jo Judge",
        "judge@poedges.test",
    )
    .await?;

    // Over Jo's limit: she can't approve it at once and may not ask either (no edit).
    let big = w.po(&w.rex, "60000").await;
    let before = written().await;
    app.post(approval_url("alpha", &big))
        .acting_as(&judge)
        .from(&page_url(&big))
        .form([version(&big).await])
        .await
        .assert_forbidden();
    assert_eq!(written().await, before);
    assert_eq!(reload(&big).await.state, PoState::Draft);

    // Within it: approved at once.
    let small = w.po(&w.rex, "50000").await;
    submit(&app, &judge, &small).await;
    assert_eq!(reload(&small).await.state, PoState::Approved);

    // Someone else's request: she may decide it, but not withdraw it.
    let waiting = w.po(&w.rex, "40000").await;
    submit(&app, &w.rex, &waiting).await;
    let before = written().await;
    app.delete(approval_url("alpha", &waiting))
        .acting_as(&judge)
        .from(&page_url(&waiting))
        .form([seen(&waiting).await])
        .await
        .assert_forbidden();
    assert_eq!(written().await, before);
    assert_eq!(reload(&waiting).await.state, PoState::ToApprove);
    decide(&app, &judge, &waiting, "approve").await.assert_redirect();
    assert_eq!(reload(&waiting).await.state, PoState::Approved);

    // And Back to draft needs edit.
    app.post(draft_url(&waiting)).acting_as(&judge).await.assert_forbidden();
    assert_eq!(reload(&waiting).await.state, PoState::Approved);

    Ok(())
}

#[laravel::test]
async fn own_pos_need_approve_own(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // Dana's own 10,000.00 PO is within her limit but hers: it waits, for Ana.
    let danas = w.po(&w.dana, "10000").await;
    submit(&app, &w.dana, &danas).await;
    let danas = reload(&danas).await;
    assert_eq!(danas.state, PoState::ToApprove);
    let reasons: Vec<String> = approval_of(&danas)
        .await
        .reasons
        .0
        .iter()
        .map(|reason| reason.code.clone())
        .collect();
    assert_eq!(reasons, ["own_document"]);
    // She can't decide her own request either.
    decide(&app, &w.dana, &danas, "approve").await.assert_forbidden();
    assert_eq!(reload(&danas).await.state, PoState::ToApprove);
    // Ana was told and decides it.
    assert_eq!(notifications_of(&w.ana).await?.len(), 1);
    decide(&app, &w.ana, &danas, "approve").await.assert_redirect();
    assert_eq!(reload(&danas).await.state, PoState::Approved);

    // Ana (approve-own, no limit) approves her own 1,000,000.00 PO at once.
    let anas = w.po(&w.ana, "1000000").await;
    submit(&app, &w.ana, &anas).await;
    let anas = reload(&anas).await;
    assert_eq!(anas.state, PoState::Approved);
    assert_eq!(approval_of(&anas).await.decided_by, Some(w.ana.id));

    Ok(())
}

#[laravel::test]
async fn a_line_editor_counts_as_own_until_approval_but_a_reorder_does_not(app: Application) -> laravel::Result<()> {
    let w = world().await?;

    // Dana only reorders the lines: still Rex's alone, so Dana approves at once.
    let reordered = w.two_line_po(&w.rex).await;
    app.put(page_url(&reordered))
        .acting_as(&w.dana)
        .json(saved_form(&reordered, &[1, 0], None).await)
        .await
        .assert_redirect();
    submit(&app, &w.dana, &reordered).await;
    assert_eq!(reload(&reordered).await.state, PoState::Approved);

    // Dana changes a price: now hers too, so it goes for approval.
    let order = w.two_line_po(&w.rex).await;
    app.put(page_url(&order))
        .acting_as(&w.dana)
        .json(saved_form(&order, &[0, 1], Some("4100")).await)
        .await
        .assert_redirect();
    submit(&app, &w.dana, &order).await;
    assert_eq!(reload(&order).await.state, PoState::ToApprove);
    let reasons: Vec<String> = approval_of(&order)
        .await
        .reasons
        .0
        .iter()
        .map(|reason| reason.text.clone())
        .collect();
    assert_eq!(reasons, ["Your own purchase order"]);

    // She withdraws and Ana changes a price after her: Dana still changed it, so it still waits.
    app.delete(approval_url("alpha", &order))
        .acting_as(&w.dana)
        .from(&page_url(&order))
        .form([seen(&order).await])
        .await
        .assert_redirect();
    app.put(page_url(&order))
        .acting_as(&w.ana)
        .json(saved_form(&order, &[0, 1], Some("4200")).await)
        .await
        .assert_redirect();
    submit(&app, &w.dana, &order).await;
    assert_eq!(reload(&order).await.state, PoState::ToApprove);
    decide(&app, &w.dana, &order, "approve").await.assert_forbidden();
    assert!(
        !listed(&app, &w.dana, "/alpha/purchase-orders?waiting_for_me=1")
            .await
            .contains(&order.number)
    );

    // Ana (approve-own) approves it; approving forgets the editors, so after Back to draft by
    // Rex, Dana may approve it at once.
    decide(&app, &w.ana, &order, "approve").await.assert_redirect();
    app.post(draft_url(&order))
        .acting_as(&w.rex)
        .from(&page_url(&order))
        .await
        .assert_redirect();
    submit(&app, &w.dana, &order).await;
    let approved = reload(&order).await;
    assert_eq!(approved.state, PoState::Approved);
    assert_eq!(approval_of(&approved).await.decided_by, Some(w.dana.id));

    Ok(())
}

#[laravel::test]
async fn a_super_admin_decides_and_sees_waiting_for_me_but_is_never_asked(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let sam = super_admin("Sam Super", "sam@poedges.test").await?;
    // Too big for Dana; Ana is Rex's only eligible approver.
    let order = w.po(&w.rex, "2000000").await;
    // Picking the super admin as the approver is refused: they aren't offered.
    let before = written().await;
    app.post(approval_url("alpha", &order))
        .acting_as(&w.rex)
        .from(&page_url(&order))
        .form([version(&order).await, ("approver_id", sam.id.to_string())])
        .await
        .assert_invalid_in("approval", &["approver_id"]);
    assert_eq!(written().await, before);

    submit(&app, &w.rex, &order).await;
    assert!(notifications_of(&sam).await?.is_empty());
    assert_eq!(notifications_of(&w.ana).await?.len(), 1);
    assert!(notifications_of(&w.dana).await?.is_empty());

    assert_eq!(
        listed(&app, &sam, "/alpha/purchase-orders?waiting_for_me=1").await,
        numbers(&[&order])
    );
    let response = app.get(page_url(&order)).acting_as(&sam).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("approval.canDecide"), Some(&Value::Bool(true)));

    decide(&app, &sam, &order, "approve").await.assert_redirect();
    let order = reload(&order).await;
    assert_eq!(order.state, PoState::Approved);
    assert_eq!(approval_of(&order).await.decided_by, Some(sam.id));
    // Ana's request notification is settled; Rex hears it from Sam.
    assert!(notifications_of(&w.ana).await?.iter().all(|n| n.read_at.is_some()));
    let to_rex = notifications_of(&w.rex).await?;
    assert_eq!(to_rex.len(), 1);
    assert_eq!(to_rex[0].actor_id, Some(sam.id));

    Ok(())
}

#[laravel::test]
async fn nobody_in_the_company_can_approve_says_so_and_waits(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // Too big for Dana, and Ana is denied approve by an override: nobody in Alpha can.
    let order = w.po(&w.rex, "2000000").await;
    create!(app::models::PermissionOverride {
        company_id: w.s.alpha.id,
        user_id: w.ana.id,
        permission: Permission::PurchaseOrdersApprove.name(),
        granted: false,
    })
    .await?;

    app.post(approval_url("alpha", &order))
        .acting_as(&w.rex)
        .from(&page_url(&order))
        .follow_redirects()
        .form([version(&order).await])
        .await
        .assert_ok()
        .assert_inertia()
        .flash(
            "toast",
            format!(
                "Approval requested for {}. Nobody in Alpha can approve ₱2,000,000.00.",
                order.number
            ),
        );
    assert_eq!(reload(&order).await.state, PoState::ToApprove);
    assert!(Notification::query().get().await?.is_empty());

    Ok(())
}

// --- State rules -------------------------------------------------------------------------------

#[laravel::test]
async fn deciding_twice_or_refusing_after_approval_is_refused(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = w.po(&w.rex, "60000").await;
    submit(&app, &w.rex, &order).await;
    decide(&app, &w.ana, &order, "approve").await.assert_redirect();
    let approval = approval_of(&order).await;
    let before = written().await;

    decide(&app, &w.ana, &order, "approve")
        .await
        .assert_invalid_in("approval", &["approval"]);
    decide(&app, &w.ana, &order, "refuse")
        .await
        .assert_invalid_in("approval", &["approval"]);
    // Withdrawing a decided request, or asking again, is refused too.
    app.delete(approval_url("alpha", &order))
        .acting_as(&w.rex)
        .from(&page_url(&order))
        .form([seen(&order).await])
        .await
        .assert_invalid_in("approval", &["approval"]);
    app.post(approval_url("alpha", &order))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .form([version(&order).await])
        .await
        .assert_invalid_in("approval", &["approval"]);

    assert_eq!(written().await, before);
    let order = reload(&order).await;
    assert_eq!(order.state, PoState::Approved);
    assert_eq!(order.approval_id, Some(approval.id));
    assert_eq!(
        Approval::find_or_fail(approval.id).await?.state,
        ApprovalState::Approved
    );
    assert_eq!(
        po_entries(&order)
            .await
            .iter()
            .filter(|entry| entry.event == "po.approved")
            .count(),
        1
    );

    Ok(())
}

#[laravel::test]
async fn a_refused_request_cannot_be_withdrawn_or_decided_again(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = w.po(&w.rex, "60000").await;
    submit(&app, &w.rex, &order).await;
    decide(&app, &w.ana, &order, "refuse").await.assert_redirect();
    assert_eq!(reload(&order).await.state, PoState::Draft);
    let before = written().await;

    app.delete(approval_url("alpha", &order))
        .acting_as(&w.rex)
        .from(&page_url(&order))
        .form([seen(&order).await])
        .await
        .assert_invalid_in("approval", &["approval"]);
    decide(&app, &w.ana, &order, "approve")
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(written().await, before);
    assert_eq!(approval_of(&order).await.state, ApprovalState::Refused);

    // Asked again, it's a new request; the old refusal stays refused.
    let old = approval_of(&order).await.id;
    submit(&app, &w.rex, &order).await;
    let again = approval_of(&order).await;
    assert_ne!(again.id, old);
    assert_eq!(again.state, ApprovalState::Open);
    assert_eq!(Approval::find_or_fail(old).await?.state, ApprovalState::Refused);

    Ok(())
}

#[laravel::test]
async fn back_to_draft_is_refused_from_every_other_state_and_writes_nothing(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.po(&w.rex, "100").await;
    let waiting = w.po(&w.rex, "60000").await;
    submit(&app, &w.rex, &waiting).await;
    let cancelled = set_po_state(&w.po(&w.rex, "100").await, PoState::Cancelled).await?;
    let partly = set_po_state(&w.po(&w.rex, "100").await, PoState::PartiallyReceived).await?;
    let received = set_po_state(&w.po(&w.rex, "100").await, PoState::Received).await?;
    let before = written().await;

    for (order, state) in [
        (&draft, PoState::Draft),
        (&waiting, PoState::ToApprove),
        (&cancelled, PoState::Cancelled),
        (&partly, PoState::PartiallyReceived),
        (&received, PoState::Received),
    ] {
        app.post(draft_url(order))
            .acting_as(&w.ana)
            .from(&page_url(order))
            .await
            .assert_redirect_back_with_errors(&["state"]);
        app.post(draft_url(order))
            .acting_as(&w.ana)
            .json(json!({}))
            .await
            .assert_invalid(&["state"]);
        assert_eq!(reload(order).await.state, state);
    }
    assert_eq!(written().await, before);
    assert_eq!(approval_of(&waiting).await.state, ApprovalState::Open);

    Ok(())
}

#[laravel::test]
async fn back_to_draft_writes_one_entry_and_needs_a_fresh_approval(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = w.po(&w.rex, "40000").await;
    submit(&app, &w.rex, &order).await;
    decide(&app, &w.dana, &order, "approve").await.assert_redirect();
    let first = approval_of(&order).await;
    let entries_before = po_entries(&order).await.len();

    app.post(draft_url(&order))
        .acting_as(&w.rex)
        .from(&page_url(&order))
        .await
        .assert_redirect();
    let after = po_entries(&order).await;
    assert_eq!(after.len(), entries_before + 1);
    let reset = after.last().expect("an entry");
    assert_eq!(reset.event, "po.reset_to_draft");
    assert_eq!(reset.user_id, Some(w.rex.id));
    let fields = changes(reset);
    assert!(
        fields.contains(&(
            "State".to_owned(),
            Some("Approved".to_owned()),
            Some("Draft".to_owned())
        )),
        "{fields:?}"
    );
    assert!(
        fields.contains(&(
            "Approval".to_owned(),
            Some("Approved".to_owned()),
            Some("Needed again".to_owned())
        )),
        "{fields:?}"
    );
    // Nobody was notified of it.
    assert!(
        notifications_of(&w.dana)
            .await?
            .iter()
            .all(|n| n.kind == NotificationKind::ApprovalRequested)
    );

    // A second Back to draft is refused, and the lines may change again.
    app.post(draft_url(&order))
        .acting_as(&w.rex)
        .json(json!({}))
        .await
        .assert_invalid(&["state"]);
    app.put(page_url(&order))
        .acting_as(&w.rex)
        .json(saved_form(&order, &[0], Some("45000")).await)
        .await
        .assert_redirect();
    assert_eq!(reload(&order).await.total, d("45000.00"));

    // Approving it again makes a new approval; the first stays as decided.
    submit(&app, &w.dana, &order).await;
    let again = reload(&order).await;
    assert_eq!(again.state, PoState::Approved);
    assert!(again.approved_at.is_some());
    assert_ne!(again.approval_id, Some(first.id));
    assert_eq!(approval_of(&again).await.amount, d("45000.00"));
    assert_eq!(Approval::find_or_fail(first.id).await?.state, ApprovalState::Approved);

    Ok(())
}

#[laravel::test]
async fn a_cancelled_po_takes_no_approval_step(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = w.po(&w.rex, "60000").await;
    submit(&app, &w.rex, &order).await;
    let request = approval_of(&order).await.id;
    app.post(format!("/alpha/purchase-orders/{}/cancellation", order.id))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .await
        .assert_redirect();
    // Cancelling settled Ana's notification and told nobody else.
    assert!(notifications_of(&w.ana).await?.iter().all(|n| n.read_at.is_some()));
    assert!(notifications_of(&w.rex).await?.is_empty());
    let before = written().await;

    decide(&app, &w.ana, &order, "approve")
        .await
        .assert_invalid_in("approval", &["approval"]);
    decide(&app, &w.ana, &order, "refuse")
        .await
        .assert_invalid_in("approval", &["approval"]);
    app.delete(approval_url("alpha", &order))
        .acting_as(&w.rex)
        .from(&page_url(&order))
        .form([seen(&order).await])
        .await
        .assert_invalid_in("approval", &["approval"]);
    app.post(approval_url("alpha", &order))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .form([version(&order).await])
        .await
        .assert_invalid_in("approval", &["approval"]);

    assert_eq!(written().await, before);
    assert_eq!(reload(&order).await.state, PoState::Cancelled);
    assert_eq!(Approval::find_or_fail(request).await?.state, ApprovalState::Withdrawn);
    // The bar on a cancelled PO offers nothing and shows no stale refusal.
    let response = app.get(page_url(&order)).acting_as(&w.ana).await;
    let page = response.assert_ok().assert_inertia();
    for key in ["canApprove", "canRequest", "canDecide", "canRefuse", "canWithdraw"] {
        assert_eq!(
            page.prop(&format!("approval.{key}")),
            Some(&Value::Bool(false)),
            "{key}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_waiting_or_approved_pos_lines_cannot_change(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = w.po(&w.rex, "60000").await;
    submit(&app, &w.rex, &order).await;
    let body = saved_form(&order, &[0], Some("1")).await;

    app.put(page_url(&order))
        .acting_as(&w.ana)
        .json(body.clone())
        .await
        .assert_invalid(&["state"]);
    decide(&app, &w.ana, &order, "approve").await.assert_redirect();
    app.put(page_url(&order))
        .acting_as(&w.ana)
        .json(body)
        .await
        .assert_invalid(&["state"]);
    let order = reload(&order).await;
    assert_eq!(order.total, d("60000.00"));
    assert_eq!(approval_of(&order).await.amount, d("60000.00"));

    Ok(())
}

// --- History -----------------------------------------------------------------------------------

#[laravel::test]
async fn each_step_writes_one_entry_by_its_user_with_no_limit_figure(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = w.po(&w.dana, "60000").await;
    let count = async || po_entries(&order).await.len();
    let start = count().await;

    app.post(approval_url("alpha", &order))
        .acting_as(&w.dana)
        .from(&page_url(&order))
        .form([version(&order).await, ("note", "  Needed by Friday  ".to_owned())])
        .await
        .assert_redirect();
    assert_eq!(count().await, start + 1);
    let requested = po_entries(&order).await.pop().expect("an entry");
    assert_eq!(requested.event, "po.approval_requested");
    assert_eq!(requested.user_id, Some(w.dana.id));
    let fields = changes(&requested);
    let reasons = fields
        .iter()
        .find(|(field, ..)| field == "Reasons")
        .and_then(|(_, _, new)| new.clone())
        .expect("reasons");
    assert_eq!(reasons, "Over Dana Lim's limit; Dana Lim's own purchase order");
    assert!(!reasons.contains("50,000"));
    assert!(
        fields.contains(&("Amount".to_owned(), None, Some("60,000.00".to_owned()))),
        "{fields:?}"
    );
    assert!(
        fields.contains(&("Note".to_owned(), None, Some("Needed by Friday".to_owned()))),
        "{fields:?}"
    );

    app.put(approval_url("alpha", &order))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .form([
            seen(&order).await,
            ("decision", "refuse".to_owned()),
            ("decision_note", "Too much".to_owned()),
        ])
        .await
        .assert_redirect();
    assert_eq!(count().await, start + 2);
    let refused = po_entries(&order).await.pop().expect("an entry");
    assert_eq!(refused.event, "po.refused");
    assert_eq!(refused.user_id, Some(w.ana.id));

    submit(&app, &w.dana, &order).await;
    app.delete(approval_url("alpha", &order))
        .acting_as(&w.dana)
        .from(&page_url(&order))
        .form([seen(&order).await])
        .await
        .assert_redirect();
    assert_eq!(count().await, start + 4);
    let withdrawn = po_entries(&order).await.pop().expect("an entry");
    assert_eq!(withdrawn.event, "po.approval_withdrawn");
    assert_eq!(withdrawn.user_id, Some(w.dana.id));

    submit(&app, &w.dana, &order).await;
    decide(&app, &w.ana, &order, "approve").await.assert_redirect();
    assert_eq!(count().await, start + 6);
    let approved = po_entries(&order).await.pop().expect("an entry");
    assert_eq!(approved.event, "po.approved");
    assert_eq!(approved.user_id, Some(w.ana.id));

    // Refused steps (a decision twice, a blank refusal, a stranger) write nothing.
    let before = written().await;
    decide(&app, &w.ana, &order, "approve")
        .await
        .assert_invalid_in("approval", &["approval"]);
    let stranger = member_in(&w.s.alpha, "Otto Outsider", "otto@poedges.test", &[]).await?;
    app.delete(approval_url("alpha", &order))
        .acting_as(&stranger)
        .form([seen(&order).await])
        .await
        .assert_forbidden();
    app.put(approval_url("alpha", &order))
        .acting_as(&w.ana)
        .from(&page_url(&order))
        .form([
            seen(&order).await,
            ("decision", "refuse".to_owned()),
            ("decision_note", " ".to_owned()),
        ])
        .await
        .assert_invalid_in("approval", &["decision_note"]);
    assert_eq!(written().await, before);

    // The History on the page reads the steps.
    let history = crate::support::page_history(&app, &w.ana, page_url(&order)).await;
    let events: Vec<&str> = history.iter().filter_map(|entry| entry["event"].as_str()).collect();
    for event in [
        "po.approval_requested",
        "po.refused",
        "po.approval_withdrawn",
        "po.approved",
    ] {
        assert!(events.contains(&event), "{event} in {events:?}");
    }

    Ok(())
}

// --- Notifications -----------------------------------------------------------------------------

#[laravel::test]
async fn a_chosen_approver_alone_is_told_but_another_may_decide(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let order = w.po(&w.rex, "40000").await;

    app.post(approval_url("alpha", &order))
        .acting_as(&w.rex)
        .from(&page_url(&order))
        .form([
            version(&order).await,
            ("approver_id", w.ana.id.to_string()),
            ("note", "Ana please".to_owned()),
        ])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash(
            "toast",
            format!("Approval requested for {} from Ana Reyes.", order.number),
        );
    assert_eq!(approval_of(&order).await.approver_id, Some(w.ana.id));
    let to_ana = notifications_of(&w.ana).await?;
    assert_eq!(to_ana.len(), 1);
    assert_eq!(to_ana[0].kind, NotificationKind::ApprovalRequested);
    assert_eq!(to_ana[0].data.0.amount.as_deref(), Some("40000.00"));
    assert_eq!(to_ana[0].data.0.number.as_deref(), Some(order.number.as_str()));
    assert!(notifications_of(&w.dana).await?.is_empty());

    // Dana wasn't picked but may decide, and still sees it in Waiting for me.
    assert_eq!(
        listed(&app, &w.dana, "/alpha/purchase-orders?waiting_for_me=1").await,
        numbers(&[&order])
    );
    decide(&app, &w.dana, &order, "refuse").await.assert_redirect();
    assert!(notifications_of(&w.ana).await?.iter().all(|n| n.read_at.is_some()));
    let to_rex = notifications_of(&w.rex).await?;
    assert_eq!(to_rex.len(), 1);
    assert_eq!(to_rex[0].kind, NotificationKind::ApprovalDecided);
    assert_eq!(to_rex[0].actor_id, Some(w.dana.id));
    assert_eq!(to_rex[0].data.0.decision.as_deref(), Some("refused"));
    assert_eq!(to_rex[0].data.0.reason.as_deref(), Some("Price too high"));

    Ok(())
}

#[laravel::test]
async fn a_request_tells_only_this_companys_eligible_approvers(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // Bea manages purchasing in Beta and only views in Alpha.
    join(&w.s.alpha, &w.bea).await?;
    crate::support::put_in_groups(&w.s.alpha, &w.bea, &["viewer"]).await?;
    let order = w.po(&w.rex, "40000").await;
    submit(&app, &w.rex, &order).await;

    let mut told: Vec<i64> = Notification::query()
        .get()
        .await?
        .into_iter()
        .map(|notification| {
            assert_eq!(notification.company_id, w.s.alpha.id);
            assert_eq!(notification.actor_id, Some(w.rex.id));
            notification.user_id
        })
        .collect();
    told.sort_unstable();
    let mut expected = vec![w.ana.id, w.dana.id];
    expected.sort_unstable();
    assert_eq!(told, expected);

    // An approval at once tells nobody.
    let small = w.po(&w.rex, "10").await;
    let before = Notification::query().count().await?;
    submit(&app, &w.ana, &small).await;
    assert_eq!(Notification::query().count().await?, before);

    Ok(())
}

// --- Throttle ----------------------------------------------------------------------------------

#[laravel::test]
async fn the_three_verbs_share_one_bucket(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.po(&w.rex, "100").await;

    app.freeze_time();
    for n in 0..30 {
        let response = match n % 3 {
            0 => {
                app.post(approval_url("alpha", &draft))
                    .acting_as(&w.dana)
                    .form([version(&draft).await])
                    .await
            }
            1 => {
                app.put(approval_url("alpha", &draft))
                    .acting_as(&w.dana)
                    .form([seen(&draft).await, ("decision", "approve".to_owned())])
                    .await
            }
            _ => {
                app.delete(approval_url("alpha", &draft))
                    .acting_as(&w.dana)
                    .form([seen(&draft).await])
                    .await
            }
        };
        assert_ne!(response.status().as_u16(), 429, "request {n}");
        if n == 0 {
            // The first approves it at once; the rest are refused as stale.
            assert_eq!(reload(&draft).await.state, PoState::Approved);
        }
    }
    let before = written().await;
    app.put(approval_url("alpha", &draft))
        .acting_as(&w.dana)
        .form([seen(&draft).await, ("decision", "approve".to_owned())])
        .await
        .assert_status(429);
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.dana)
        .form([version(&draft).await])
        .await
        .assert_status(429);
    assert_eq!(written().await, before);

    Ok(())
}

// --- The `approval` error bag --------------------------------------------------------------------

#[laravel::test]
async fn every_verbs_refusals_come_back_in_the_approval_bag(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.po(&w.rex, "60000").await;
    let long = "x".repeat(501);

    // POST: note, approver_id, approval.
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.rex)
        .from(&page_url(&draft))
        .form([version(&draft).await, ("note", long.clone())])
        .await
        .assert_invalid_in("approval", &["note"]);
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.rex)
        .from(&page_url(&draft))
        .form([version(&draft).await, ("approver_id", w.bea.id.to_string())])
        .await
        .assert_invalid_in("approval", &["approver_id"]);
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.rex)
        .from(&page_url(&draft))
        .form([version(&draft).await, ("approver_id", "abc".to_owned())])
        .await
        .assert_invalid_in("approval", &["approver_id"]);
    assert_eq!(reload(&draft).await.state, PoState::Draft);

    // PUT: decision, decision_note, approval.
    app.put(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .from(&page_url(&draft))
        .form([seen(&draft).await])
        .await
        .assert_invalid_in("approval", &["decision"]);
    submit(&app, &w.rex, &draft).await;
    app.put(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .from(&page_url(&draft))
        .form([
            seen(&draft).await,
            ("decision", "refuse".to_owned()),
            ("decision_note", long.clone()),
        ])
        .await
        .assert_invalid_in("approval", &["decision_note"]);
    app.put(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .from(&page_url(&draft))
        .form([
            seen(&draft).await,
            ("decision", "refuse".to_owned()),
            ("decision_note", "bad\u{202E}txt".to_owned()),
        ])
        .await
        .assert_invalid_in("approval", &["decision_note"]);
    assert_eq!(reload(&draft).await.state, PoState::ToApprove);

    // DELETE: approval (nothing waiting on another draft).
    let other = w.po(&w.rex, "1").await;
    app.delete(approval_url("alpha", &other))
        .acting_as(&w.rex)
        .from(&page_url(&other))
        .form([seen(&other).await])
        .await
        .assert_invalid_in("approval", &["approval"]);

    Ok(())
}

// --- Crafted bodies: 422, never 500 --------------------------------------------------------------

#[laravel::test]
async fn crafted_bodies_are_refused_and_never_500(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.po(&w.rex, "60000").await;
    let before = written().await;

    for body in [
        json!({ "approver_id": "abc" }),
        json!({ "approver_id": 1.5 }),
        json!({ "approver_id": [1] }),
        json!({ "approver_id": i64::MAX }),
        json!({ "approver_id": -1 }),
        json!({ "approver_id": "99999999999999999999999" }),
        json!({ "note": ["a"] }),
        json!({ "note": { "a": 1 } }),
        json!({ "note": "x".repeat(501) }),
        json!({ "note": "a\u{0000}b" }),
        json!({ "note": "a\u{202E}b" }),
        json!({ "note": "y".repeat(200_000) }),
    ] {
        let response = app
            .post(approval_url("alpha", &draft))
            .acting_as(&w.rex)
            .json(with(body.clone(), version(&draft).await))
            .await;
        assert_eq!(response.status().as_u16(), 422, "{body:.80}: {}", response.text());
    }
    assert_eq!(reload(&draft).await.state, PoState::Draft);
    assert_eq!(written().await, before);

    submit(&app, &w.rex, &draft).await;
    let before = written().await;
    for body in [
        json!({}),
        json!({ "decision": null }),
        json!({ "decision": 1 }),
        json!({ "decision": true }),
        json!({ "decision": "APPROVE" }),
        json!({ "decision": ["approve"] }),
        json!({ "decision": "withdraw" }),
        json!({ "decision": "refuse" }),
        json!({ "decision": "refuse", "decision_note": "" }),
        json!({ "decision": "refuse", "decision_note": "\u{200B}\u{00A0} " }),
        json!({ "decision": "refuse", "decision_note": 42 }),
        json!({ "decision": "refuse", "decision_note": "x".repeat(501) }),
        json!({ "decision": "refuse", "decision_note": "a\u{0000}b" }),
    ] {
        let response = app
            .put(approval_url("alpha", &draft))
            .acting_as(&w.ana)
            .json(with(body.clone(), seen(&draft).await))
            .await;
        assert_eq!(response.status().as_u16(), 422, "{body:.80}: {}", response.text());
    }
    assert_eq!(reload(&draft).await.state, PoState::ToApprove);
    assert_eq!(written().await, before);

    // Extra fields (a state, an amount, someone else as decider) are ignored.
    app.put(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .json(with(
            json!({
                "decision": "approve",
                "decided_by": w.vic.id,
                "amount": "1.00",
                "state": "refused",
            }),
            seen(&draft).await,
        ))
        .await
        .assert_redirect();
    let approval = approval_of(&draft).await;
    assert_eq!(approval.state, ApprovalState::Approved);
    assert_eq!(approval.decided_by, Some(w.ana.id));
    assert_eq!(approval.amount, d("60000.00"));

    // A note of exactly 500 characters is fine; a body sent to DELETE is ignored.
    let edge = w.po(&w.rex, "60000").await;
    app.post(approval_url("alpha", &edge))
        .acting_as(&w.rex)
        .json(with(
            json!({ "note": "z".repeat(500), "approver_id": null }),
            version(&edge).await,
        ))
        .await
        .assert_redirect();
    assert_eq!(
        approval_of(&edge).await.request_note.map(|note| note.chars().count()),
        Some(500)
    );
    app.delete(approval_url("alpha", &edge))
        .acting_as(&w.rex)
        .json(with(
            json!({ "state": "approved", "anything": [1, 2] }),
            seen(&edge).await,
        ))
        .await
        .assert_redirect();
    assert_eq!(reload(&edge).await.state, PoState::Draft);

    Ok(())
}

// --- Waiting for me: Group by and the arrows ------------------------------------------------------

#[laravel::test]
async fn waiting_for_me_groups_and_arrows_follow_the_users_requests(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let bolts = supplier(&w.s.alpha, "Bolt Works").await?;
    let small = w.po(&w.rex, "10000").await;
    let big = w.po(&w.rex, "60000").await;
    let other_supplier = purchase_order(&w.s.alpha, &bolts, &w.rex, vec![po_line(&w.bolt, "1", "20000")]).await?;
    let danas_own = w.po(&w.dana, "30000").await;
    let draft = w.po(&w.rex, "5").await;
    for order in [&small, &big, &other_supplier] {
        submit(&app, &w.rex, order).await;
    }
    submit(&app, &w.dana, &danas_own).await;

    // Dana: the two within her limit and not hers.
    let url = "/alpha/purchase-orders?waiting_for_me=1&group_by=supplier&sort=total";
    let response = app.get(url).acting_as(&w.dana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("groups").cloned(),
        Some(json!([
            { "key": w.acme.id.to_string(), "label": "Acme Supply", "count": 1 },
            { "key": bolts.id.to_string(), "label": "Bolt Works", "count": 1 },
        ]))
    );
    let response = app
        .get("/alpha/purchase-orders?waiting_for_me=1&group_by=state")
        .acting_as(&w.dana)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("groups").cloned(),
        Some(json!([{ "key": "to_approve", "label": "To approve", "count": 2 }]))
    );
    assert_eq!(page.prop("filters.waiting_for_me"), Some(&json!("1")));

    // Ana: all four waiting, and the arrows walk them in the list's order.
    let response = app
        .get("/alpha/purchase-orders?waiting_for_me=1&sort=total")
        .acting_as(&w.ana)
        .await;
    let page = response.assert_ok().assert_inertia();
    let ids: Vec<i64> = page
        .prop("purchaseOrders.data")
        .expect("rows")
        .as_array()
        .expect("a list")
        .iter()
        .map(|row| row["id"].as_i64().expect("an id"))
        .collect();
    assert_eq!(ids, [small.id, other_supplier.id, danas_own.id, big.id]);
    for (index, id) in ids.iter().enumerate() {
        let response = app
            .get(format!("/alpha/purchase-orders/{id}?waiting_for_me=1&sort=total"))
            .acting_as(&w.ana)
            .await;
        let page = response.assert_ok().assert_inertia().load_deferred_props().await;
        assert_eq!(
            page.prop("neighbours").cloned(),
            Some(json!({
                "position": index + 1,
                "total": 4,
                "previousId": index.checked_sub(1).map(|before| ids[before]),
                "nextId": ids.get(index + 1),
                "page": 1,
            })),
            "row {index}"
        );
    }
    // A PO not waiting on her has no arrows under the filter; for Dana, her own one neither.
    for (user, order) in [(&w.ana, &draft), (&w.dana, &danas_own)] {
        let response = app
            .get(format!("/alpha/purchase-orders/{}?waiting_for_me=1", order.id))
            .acting_as(user)
            .await;
        let page = response.assert_ok().assert_inertia().load_deferred_props().await;
        assert_eq!(page.prop("neighbours"), Some(&Value::Null));
    }

    // The export with the filter writes "Waiting for me" and Dana's two rows.
    let exporter = custom_member(
        &w.s.alpha,
        "Exporters",
        &[
            Permission::PurchaseOrdersView,
            Permission::PurchaseOrdersApprove,
            Permission::DataExport,
        ],
        Some("50000"),
        "Exa Porter",
        "exa@poedges.test",
    )
    .await?;
    app.get("/alpha/purchase-orders/export?waiting_for_me=1")
        .acting_as(&exporter)
        .header("accept", "application/json")
        .await
        .assert_ok();
    let exported = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .first_or_fail()
        .await?;
    let fields = changes(&exported);
    assert!(
        fields.contains(&("Filters".to_owned(), None, Some("Waiting for me".to_owned()))),
        "{fields:?}"
    );
    // Small (10,000) and Bolt Works (20,000) and Dana's (30,000; not Exa's own): three rows.
    assert!(
        fields.contains(&("Rows".to_owned(), None, Some("3".to_owned()))),
        "{fields:?}"
    );

    Ok(())
}
