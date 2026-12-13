//! Sprint 17 slice A3: Approve, Request approval, Refuse and Withdraw on requisitions,
//! To approve and Waiting for me on the list, and their notifications without an amount.

use crate::support::{
    TwoCompanies, assert_cannot_reach, entries, join, member_in, notifications_of, override_access, page_history,
    product, put_in_groups, req_line, requisition, set_approval_limit, supplier, two_companies,
};
use app::access::{self, Permission};
use app::approvals::{self, Approvable, OVER_LIMIT, OWN_DOCUMENT};
use app::audit;
use app::models::{
    Approval, ApprovalState, AuditLog, Company, Group, GroupUser, NotificationKind, Partner, Product, Requisition,
    RequisitionLine, RequisitionState, User,
};
use laravel::model::{create, joined, update};
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Alpha and Beta. In Alpha: Ana (Purchase: Manager: approve, approve-own, reject), Dana (approves
/// requisitions, without approve-own or reject; her PO limit is 1.00), Rex (Inventory: User: asks
/// for stock), Ria (refuses only: view and reject), Vic (Viewer). Bea manages purchasing in Beta.
/// Acme Supply and a Hex bolt M8.
struct Setup {
    s: TwoCompanies,
    ana: User,
    dana: User,
    rex: User,
    ria: User,
    vic: User,
    bea: User,
    acme: Partner,
    bolt: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    // A PO limit must never count for requisitions.
    set_approval_limit(&s.alpha, "purchase_user", Some("1")).await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@req-approvals.test", &["purchase_manager"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@req-approvals.test", &["purchase_user"]).await?;
    in_new_group(
        &s.alpha,
        &dana,
        "Requisition approvers",
        &[Permission::RequisitionsView, Permission::RequisitionsApprove],
    )
    .await?;
    let rex = member_in(&s.alpha, "Rex Requester", "rex@req-approvals.test", &["inventory_user"]).await?;
    let ria = member_in(&s.alpha, "Ria Refuser", "ria@req-approvals.test", &[]).await?;
    in_new_group(
        &s.alpha,
        &ria,
        "Requisition refusers",
        &[Permission::RequisitionsView, Permission::RequisitionsReject],
    )
    .await?;
    let vic = member_in(&s.alpha, "Vic Viewer", "vic@req-approvals.test", &["viewer"]).await?;
    let bea = member_in(&s.beta, "Bea Boss", "bea@req-approvals.test", &["purchase_manager"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    Ok(Setup {
        s,
        ana,
        dana,
        rex,
        ria,
        vic,
        bea,
        acme,
        bolt,
    })
}

/// Puts `user` in a new group of `company` holding exactly `permissions`.
async fn in_new_group(company: &Company, user: &User, name: &str, permissions: &[Permission]) -> laravel::Result<()> {
    audit::transaction(async || {
        let group = create!(Group {
            company_id: company.id,
            name: name,
            app: Some("purchase"),
            level: 9,
        })
        .await?;
        access::set_group_permissions(&group, permissions).await?;
        group
            .users()
            .attach((user, joined!(GroupUser { company_id: company.id })))
            .await
    })
    .await
}

impl Setup {
    /// A draft in Alpha by `by` with one line of 5 Hex bolt M8 from Acme Supply.
    async fn draft(&self, by: &User) -> Requisition {
        requisition(&self.s.alpha, by, vec![req_line(&self.bolt, "5").from(&self.acme)])
            .await
            .expect("a requisition")
    }
}

fn page_url(requisition: &Requisition) -> String {
    format!("/alpha/requisitions/{}", requisition.id)
}

fn approval_url(code: &str, requisition: &Requisition) -> String {
    format!("/{code}/requisitions/{}/approval", requisition.id)
}

async fn reload(requisition: &Requisition) -> Requisition {
    Requisition::find_or_fail(requisition.id)
        .await
        .expect("the requisition")
}

async fn approval_of(requisition: &Requisition) -> Approval {
    Approval::find_or_fail(reload(requisition).await.approval_id.expect("an approval"))
        .await
        .expect("the approval")
}

/// What the page sends with Approve or Request approval: the approval bar's version.
async fn version(requisition: &Requisition) -> (&'static str, String) {
    ("version", Approvable::version(&reload(requisition).await))
}

/// What the page sends with Approve, Refuse or Withdraw: the open request it showed (0: none).
async fn seen(requisition: &Requisition) -> (&'static str, String) {
    (
        "approval_id",
        reload(requisition).await.approval_id.unwrap_or(0).to_string(),
    )
}

/// The approval bar's props on the requisition page, as `user` sees it.
async fn bar(app: &Application, user: &User, requisition: &Requisition) -> Value {
    let response = app.get(page_url(requisition)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("approval").cloned().unwrap_or(Value::Null)
}

fn reason_codes(bar: &Value) -> Vec<String> {
    bar["reasons"]
        .as_array()
        .expect("reasons")
        .iter()
        .map(|reason| reason["code"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The requisition's history events, oldest first.
async fn events(requisition: &Requisition) -> Vec<String> {
    entries(Requisition::RECORD_TYPE, requisition.id)
        .await
        .expect("entries")
        .into_iter()
        .map(|entry| entry.event)
        .collect()
}

/// The latest entry of `event` on the requisition.
async fn entry(requisition: &Requisition, event: &str) -> AuditLog {
    entries(Requisition::RECORD_TYPE, requisition.id)
        .await
        .expect("entries")
        .into_iter()
        .rev()
        .find(|entry| entry.event == event)
        .unwrap_or_else(|| panic!("no {event} entry"))
}

fn fields(entry: &AuditLog) -> Vec<&str> {
    entry.changes.0.iter().map(|change| change.field.as_str()).collect()
}

fn changed(entry: &AuditLog, field: &str) -> Option<String> {
    entry
        .changes
        .0
        .iter()
        .find(|change| change.field == field)
        .unwrap_or_else(|| panic!("no {field} change in {}", entry.event))
        .new
        .clone()
}

/// Approve or Request approval as `user`, from the page.
async fn submit(app: &Application, user: &User, requisition: &Requisition) -> TestResponse {
    app.post(approval_url("alpha", requisition))
        .acting_as(user)
        .from(&page_url(requisition))
        .form([version(requisition).await])
        .await
}

/// Request approval as `user`: it must wait (not approved at once).
async fn request(app: &Application, user: &User, requisition: &Requisition) {
    submit(app, user, requisition).await.assert_redirect();
    assert_eq!(
        reload(requisition).await.state,
        RequisitionState::ToApprove,
        "the request waits"
    );
}

/// Approve the open request as `user`, from the page.
async fn approve(app: &Application, user: &User, requisition: &Requisition) -> TestResponse {
    app.put(approval_url("alpha", requisition))
        .acting_as(user)
        .from(&page_url(requisition))
        .form([seen(requisition).await, ("decision", "approve".to_owned())])
        .await
}

/// Refuse the open request as `user` with `reason`, from the page.
async fn refuse(app: &Application, user: &User, requisition: &Requisition, reason: &str) -> TestResponse {
    app.put(approval_url("alpha", requisition))
        .acting_as(user)
        .from(&page_url(requisition))
        .form([
            seen(requisition).await,
            ("decision", "refuse".to_owned()),
            ("decision_note", reason.to_owned()),
        ])
        .await
}

async fn withdraw(app: &Application, user: &User, requisition: &Requisition) -> TestResponse {
    app.delete(approval_url("alpha", requisition))
        .acting_as(user)
        .from(&page_url(requisition))
        .form([seen(requisition).await])
        .await
}

/// The requisition form as its page sends it, every line with its id, and the version shown.
async fn saved_form(requisition: &Requisition) -> laravel::Result<Value> {
    let requisition = reload(requisition).await;
    let lines: Vec<Value> = RequisitionLine::query()
        .filter(RequisitionLine::requisition_id.eq(requisition.id))
        .order_by(RequisitionLine::position)
        .get()
        .await?
        .into_iter()
        .map(|line| {
            json!({
                "id": line.id,
                "product_id": line.product_id,
                "quantity": line.quantity.to_string(),
                "unit_id": line.unit_id,
                "supplier_id": line.supplier_id,
                "note": line.note,
            })
        })
        .collect();
    Ok(json!({
        "needed_by": null,
        "reason": requisition.reason,
        "lines": lines,
        "version": requisition.version(),
    }))
}

/// `user`'s latest notification lines in Alpha, as the bell loads them.
async fn bell(app: &Application, user: &User) -> Vec<Value> {
    let response = app.get("/alpha/notifications/latest").acting_as(user).await;
    response.assert_ok();
    response.json().as_array().cloned().expect("lines")
}

// --- Request approval and approve at once ------------------------------------------------------

#[laravel::test]
async fn request_approval_waits_and_notifies_the_approvers_without_an_amount(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.rex).await;

    // Rex can't approve: the bar offers Request approval, with no amount anywhere.
    let for_rex = bar(&app, &w.rex, &draft).await;
    assert_eq!(for_rex["canApprove"], false);
    assert_eq!(for_rex["canRequest"], true);
    assert_eq!(reason_codes(&for_rex), ["no_permission", OWN_DOCUMENT]);

    app.post(approval_url("alpha", &draft))
        .acting_as(&w.rex)
        .from(&page_url(&draft))
        .form([version(&draft).await, ("note", "  For the March job  ".to_owned())])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .component("requisitions/Form")
        .flash(
            "toast",
            format!("Approval requested for {} from Ana Reyes and Dana Lim.", draft.number),
        );

    let waiting = reload(&draft).await;
    assert_eq!(waiting.state, RequisitionState::ToApprove);
    let approval = approval_of(&waiting).await;
    assert_eq!(approval.state, ApprovalState::Open);
    assert_eq!(approval.requested_by, Some(w.rex.id));
    assert_eq!(approval.request_note.as_deref(), Some("For the March job"));
    assert_eq!(approval.amount, Decimal::default());

    // Ana and Dana may approve; Ria only refuses, Vic only views, Bea is in Beta.
    for approver in [&w.ana, &w.dana] {
        let sent = notifications_of(approver).await?;
        assert_eq!(sent.len(), 1, "{}", approver.name);
        assert_eq!(sent[0].kind, NotificationKind::ApprovalRequested);
        assert_eq!(sent[0].company_id, w.s.alpha.id);
        assert_eq!(sent[0].data.0.number.as_deref(), Some(draft.number.as_str()));
        assert_eq!(sent[0].data.0.amount, None);
    }
    for other in [&w.rex, &w.ria, &w.vic, &w.bea] {
        assert!(notifications_of(other).await?.is_empty(), "{}", other.name);
    }
    let lines = bell(&app, &w.ana).await;
    assert_eq!(lines[0]["label"], json!(draft.number));
    assert_eq!(lines[0]["data"], json!({ "number": draft.number }));

    // History: no Amount change, only reasons and the note.
    let requested = entry(&draft, "requisition.approval_requested").await;
    assert_eq!(requested.user_id, Some(w.rex.id));
    assert!(!fields(&requested).contains(&"Amount"), "{:?}", fields(&requested));
    assert_eq!(
        changed(&requested, "Reasons").as_deref(),
        Some("Rex Requester can't approve requisitions; Rex Requester's own requisition")
    );
    assert_eq!(changed(&requested, "Note").as_deref(), Some("For the March job"));

    // The bar: Ana may approve and refuse, Rex may withdraw; no amount is sent.
    let for_ana = bar(&app, &w.ana, &draft).await;
    assert_eq!(for_ana["canDecide"], true);
    assert_eq!(for_ana["canRefuse"], true);
    assert_eq!(for_ana["approval"]["state"], "open");
    assert_eq!(for_ana["approval"]["requestedBy"], "Rex Requester");
    assert!(for_ana["approval"].get("amount").is_none());
    let for_rex = bar(&app, &w.rex, &draft).await;
    assert_eq!(for_rex["requestedByMe"], true);
    assert_eq!(for_rex["canWithdraw"], true);
    assert_eq!(for_rex["canDecide"], false);
    assert_eq!(for_rex["canRefuse"], false);

    // Rex may pick among the approvers: never himself, Ria, Vic or a super admin.
    let response = app
        .get(format!("/alpha/approvers?type=requisition&id={}", draft.id))
        .acting_as(&w.rex)
        .await;
    response.assert_ok();
    assert_eq!(
        response.json(),
        json!([{ "id": w.ana.id, "name": "Ana Reyes" }, { "id": w.dana.id, "name": "Dana Lim" }])
    );

    Ok(())
}

#[laravel::test]
async fn approving_at_once_empties_the_editors_and_writes_its_entry(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    // Ana created it and holds approve-own: she approves at once.
    let draft = w.draft(&w.ana).await;
    assert_eq!(bar(&app, &w.ana, &draft).await["canApprove"], true);

    app.post(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .from(&page_url(&draft))
        .form([version(&draft).await])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", format!("Requisition {} approved.", draft.number));
    let approved = reload(&draft).await;
    assert_eq!(approved.state, RequisitionState::Approved);
    assert!(approved.approved_at.is_some());
    assert!(approved.editor_ids.0.is_empty());
    let approval = approval_of(&approved).await;
    assert_eq!(approval.state, ApprovalState::Approved);
    assert_eq!(approval.decided_by, Some(w.ana.id));
    assert_eq!(entry(&draft, "requisition.approved").await.user_id, Some(w.ana.id));
    // Nobody was asked.
    assert!(notifications_of(&w.dana).await?.is_empty());

    // Dana approves Rex's at once: not hers, and her PO limit of 1.00 doesn't count.
    let rexs = w.draft(&w.rex).await;
    let for_dana = bar(&app, &w.dana, &rexs).await;
    assert_eq!(for_dana["canApprove"], true);
    assert!(reason_codes(&for_dana).is_empty());
    submit(&app, &w.dana, &rexs).await.assert_redirect();
    assert_eq!(reload(&rexs).await.state, RequisitionState::Approved);

    Ok(())
}

#[laravel::test]
async fn approving_never_gives_an_over_limit_reason(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.dana).await;
    let huge: Decimal = "999999999999.99".parse().expect("an amount");

    // Whatever the amount, only "own" and "no permission" can stand in the way.
    let for_dana = approvals::reasons(&w.dana, &w.s.alpha, &reload(&draft).await, &huge, None).await?;
    let codes: Vec<&str> = for_dana.iter().map(|reason| reason.code.as_str()).collect();
    assert_eq!(codes, [OWN_DOCUMENT]);
    let for_ana = approvals::reasons(&w.ana, &w.s.alpha, &reload(&draft).await, &huge, None).await?;
    assert!(for_ana.is_empty());
    let for_rex = approvals::reasons(&w.rex, &w.s.alpha, &reload(&draft).await, &huge, None).await?;
    assert!(for_rex.iter().all(|reason| reason.code != OVER_LIMIT));

    // Dana's request stores only "own", and no approval ever carries an over-limit reason.
    request(&app, &w.dana, &draft).await;
    let stored: Vec<String> = approval_of(&draft)
        .await
        .reasons
        .0
        .iter()
        .map(|reason| reason.code.clone())
        .collect();
    assert_eq!(stored, [OWN_DOCUMENT]);

    Ok(())
}

// --- Own requisitions -------------------------------------------------------------------------

#[laravel::test]
async fn dana_cannot_approve_her_own_without_approve_own(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let hers = w.draft(&w.dana).await;

    let for_dana = bar(&app, &w.dana, &hers).await;
    assert_eq!(for_dana["canApprove"], false);
    assert_eq!(for_dana["canRequest"], true);
    assert_eq!(for_dana["reasons"][0]["text"], "Your own requisition");

    // Her Approve becomes Request approval: it waits for Ana, not for her.
    request(&app, &w.dana, &hers).await;
    assert_eq!(notifications_of(&w.ana).await?.len(), 1);
    assert!(notifications_of(&w.dana).await?.is_empty());
    assert_eq!(bar(&app, &w.dana, &hers).await["canDecide"], false);
    approve(&app, &w.dana, &hers).await.assert_forbidden();
    assert_eq!(reload(&hers).await.state, RequisitionState::ToApprove);

    // Ana (approve-own isn't needed: it isn't hers) approves it.
    app.put(approval_url("alpha", &hers))
        .acting_as(&w.ana)
        .from(&page_url(&hers))
        .form([seen(&hers).await, ("decision", "approve".to_owned())])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", format!("Requisition {} approved.", hers.number));
    assert_eq!(reload(&hers).await.state, RequisitionState::Approved);
    // Dana hears it from Ana.
    let to_dana = notifications_of(&w.dana).await?;
    assert_eq!(to_dana.len(), 1);
    assert_eq!(to_dana[0].kind, NotificationKind::ApprovalDecided);
    assert_eq!(to_dana[0].data.0.decision.as_deref(), Some("approved"));
    assert_eq!(to_dana[0].data.0.amount, None);

    Ok(())
}

#[laravel::test]
async fn dana_cannot_approve_one_whose_lines_she_changed(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let rexs = w.draft(&w.rex).await;
    // Dana holds `requisitions:edit` (Purchase: User) and changes a quantity: she is an editor.
    let mut body = saved_form(&rexs).await?;
    body["lines"][0]["quantity"] = json!("7");
    app.put(page_url(&rexs))
        .acting_as(&w.dana)
        .json(body)
        .await
        .assert_redirect();
    assert!(reload(&rexs).await.editor_ids.0.contains(&w.dana.id));

    // Her Approve waits, as on her own.
    let for_dana = bar(&app, &w.dana, &rexs).await;
    assert_eq!(for_dana["canApprove"], false);
    assert_eq!(reason_codes(&for_dana), [OWN_DOCUMENT]);

    // Rex asks: Dana isn't asked, and can't approve it.
    request(&app, &w.rex, &rexs).await;
    assert!(notifications_of(&w.dana).await?.is_empty());
    assert_eq!(notifications_of(&w.ana).await?.len(), 1);
    approve(&app, &w.dana, &rexs).await.assert_forbidden();
    assert_eq!(reload(&rexs).await.state, RequisitionState::ToApprove);

    // Approving empties the editors.
    approve(&app, &w.ana, &rexs).await.assert_redirect();
    assert!(reload(&rexs).await.editor_ids.0.is_empty());

    Ok(())
}

// --- Refuse -----------------------------------------------------------------------------------

#[laravel::test]
async fn refusing_needs_requisitions_reject_and_a_reason(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;

    // Dana may approve but not refuse.
    assert_eq!(bar(&app, &w.dana, &draft).await["canRefuse"], false);
    refuse(&app, &w.dana, &draft, "Too many").await.assert_forbidden();
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);

    // Ria may refuse but not approve.
    let for_ria = bar(&app, &w.ria, &draft).await;
    assert_eq!(for_ria["canRefuse"], true);
    assert_eq!(for_ria["canDecide"], false);
    approve(&app, &w.ria, &draft).await.assert_forbidden();
    // A refusal needs its reason.
    refuse(&app, &w.ria, &draft, "   ")
        .await
        .assert_invalid_in("approval", &["decision_note"]);
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);

    app.put(approval_url("alpha", &draft))
        .acting_as(&w.ria)
        .from(&page_url(&draft))
        .form([
            seen(&draft).await,
            ("decision", "refuse".to_owned()),
            ("decision_note", "  Order it next month  ".to_owned()),
        ])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", format!("Requisition {} refused.", draft.number));
    let back = reload(&draft).await;
    assert_eq!(back.state, RequisitionState::Draft);
    let approval = approval_of(&back).await;
    assert_eq!(approval.state, ApprovalState::Refused);
    assert_eq!(approval.decided_by, Some(w.ria.id));
    assert_eq!(approval.decision_note.as_deref(), Some("Order it next month"));
    let refused = entry(&draft, "requisition.refused").await;
    assert_eq!(refused.user_id, Some(w.ria.id));
    assert_eq!(changed(&refused, "Reason").as_deref(), Some("Order it next month"));

    // Rex hears why; the approvers' requests are settled; the draft shows the reason.
    let to_rex = notifications_of(&w.rex).await?;
    assert_eq!(to_rex.len(), 1);
    assert_eq!(to_rex[0].kind, NotificationKind::ApprovalDecided);
    assert_eq!(to_rex[0].data.0.decision.as_deref(), Some("refused"));
    assert_eq!(to_rex[0].data.0.reason.as_deref(), Some("Order it next month"));
    assert!(notifications_of(&w.ana).await?.iter().all(|n| n.read_at.is_some()));
    let for_rex = bar(&app, &w.rex, &draft).await;
    assert_eq!(for_rex["approval"]["state"], "refused");
    assert_eq!(for_rex["approval"]["decisionNote"], "Order it next month");
    assert_eq!(for_rex["canRequest"], true);

    Ok(())
}

#[laravel::test]
async fn reject_is_read_fresh_under_the_lock(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;
    let seen = reload(&draft).await.approval_id;

    // Ria's grants were read before her reject was taken away (a cached check would pass).
    assert!(access::allows(&w.ria, &w.s.alpha, Permission::RequisitionsReject).await?);
    override_access(&w.s.alpha, &w.ria, &[(Permission::RequisitionsReject, false)]).await?;
    let refused = approvals::refuse::<Requisition>(&w.ria, &w.s.alpha, draft.id, seen, "No")
        .await
        .expect_err("refused");
    assert_eq!(refused.status(), 403);

    // The same for approve.
    assert!(access::allows(&w.dana, &w.s.alpha, Permission::RequisitionsApprove).await?);
    override_access(&w.s.alpha, &w.dana, &[(Permission::RequisitionsApprove, false)]).await?;
    let refused = approvals::approve::<Requisition>(&w.dana, &w.s.alpha, draft.id, seen)
        .await
        .expect_err("refused");
    assert_eq!(refused.status(), 403);
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);

    // And approve-own: Ana created this one; without approve-own she can't decide it.
    let anas = w.draft(&w.ana).await;
    request(&app, &w.rex, &anas).await;
    let anas_seen = reload(&anas).await.approval_id;
    assert!(access::allows(&w.ana, &w.s.alpha, Permission::RequisitionsApproveOwn).await?);
    override_access(&w.s.alpha, &w.ana, &[(Permission::RequisitionsApproveOwn, false)]).await?;
    for result in [
        approvals::approve::<Requisition>(&w.ana, &w.s.alpha, anas.id, anas_seen).await,
        approvals::refuse::<Requisition>(&w.ana, &w.s.alpha, anas.id, anas_seen, "No").await,
    ] {
        assert_eq!(result.expect_err("refused").status(), 403);
    }
    assert_eq!(reload(&anas).await.state, RequisitionState::ToApprove);

    Ok(())
}

#[laravel::test]
async fn refusing_your_own_needs_approve_own(app: Application) -> laravel::Result<()> {
    let w = setup().await?;

    // Ria created it: Rex asks, and she can't refuse it.
    let created = w.draft(&w.ria).await;
    request(&app, &w.rex, &created).await;
    assert_eq!(bar(&app, &w.ria, &created).await["canRefuse"], false);
    refuse(&app, &w.ria, &created, "No").await.assert_forbidden();
    assert_eq!(reload(&created).await.state, RequisitionState::ToApprove);

    // Ria changed its lines since its last approval: the same.
    let edited = w.draft(&w.rex).await;
    let mut row = reload(&edited).await;
    audit::transaction(async || {
        update!(row {
            editor_ids: laravel::db::Json(vec![w.rex.id, w.ria.id]),
        })
        .await
    })
    .await?;
    request(&app, &w.rex, &edited).await;
    assert_eq!(bar(&app, &w.ria, &edited).await["canRefuse"], false);
    refuse(&app, &w.ria, &edited, "No").await.assert_forbidden();
    assert_eq!(reload(&edited).await.state, RequisitionState::ToApprove);

    // Rhea (view, edit, reject) asked for its approval herself: the same.
    let rhea = member_in(&w.s.alpha, "Rhea Refuser", "rhea@req-approvals.test", &[]).await?;
    in_new_group(
        &w.s.alpha,
        &rhea,
        "Editing refusers",
        &[
            Permission::RequisitionsView,
            Permission::RequisitionsEdit,
            Permission::RequisitionsReject,
        ],
    )
    .await?;
    let asked = w.draft(&w.rex).await;
    request(&app, &rhea, &asked).await;
    assert_eq!(bar(&app, &rhea, &asked).await["canRefuse"], false);
    refuse(&app, &rhea, &asked, "No").await.assert_forbidden();
    assert_eq!(reload(&asked).await.state, RequisitionState::ToApprove);

    // With approve-own, Rio refuses one he created.
    let rio = member_in(&w.s.alpha, "Rio Refuser", "rio@req-approvals.test", &[]).await?;
    in_new_group(
        &w.s.alpha,
        &rio,
        "Own refusers",
        &[
            Permission::RequisitionsView,
            Permission::RequisitionsReject,
            Permission::RequisitionsApproveOwn,
        ],
    )
    .await?;
    let his = w.draft(&rio).await;
    request(&app, &w.rex, &his).await;
    assert_eq!(bar(&app, &rio, &his).await["canRefuse"], true);
    refuse(&app, &rio, &his, "Not needed").await.assert_redirect();
    assert_eq!(reload(&his).await.state, RequisitionState::Draft);

    Ok(())
}

// --- Withdraw, stale pages, read-only lines ---------------------------------------------------

#[laravel::test]
async fn withdraw_reads_edit_fresh_under_the_lock(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.dana).await;
    request(&app, &w.dana, &draft).await;
    let seen = reload(&draft).await.approval_id;

    // Rex's grants were read while he still held edit (a cached check would let him withdraw).
    assert!(access::allows(&w.rex, &w.s.alpha, Permission::RequisitionsEdit).await?);
    override_access(&w.s.alpha, &w.rex, &[(Permission::RequisitionsEdit, false)]).await?;
    let refused = approvals::withdraw::<Requisition>(&w.rex, &w.s.alpha, draft.id, seen)
        .await
        .expect_err("refused");
    assert_eq!(refused.status(), 403);
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);

    // The requester may always withdraw.
    approvals::withdraw::<Requisition>(&w.dana, &w.s.alpha, draft.id, seen).await?;
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);

    Ok(())
}

#[laravel::test]
async fn withdraw_takes_it_back_to_draft(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;

    // Ria (no edit, not the requester) can't withdraw it.
    assert_eq!(bar(&app, &w.ria, &draft).await["canWithdraw"], false);
    withdraw(&app, &w.ria, &draft).await.assert_forbidden();

    app.delete(approval_url("alpha", &draft))
        .acting_as(&w.rex)
        .from(&page_url(&draft))
        .form([seen(&draft).await])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", format!("Approval request for {} withdrawn.", draft.number));
    let back = reload(&draft).await;
    assert_eq!(back.state, RequisitionState::Draft);
    assert_eq!(approval_of(&back).await.state, ApprovalState::Withdrawn);
    assert!(notifications_of(&w.ana).await?.iter().all(|n| n.read_at.is_some()));
    let withdrawn = entry(&draft, "requisition.approval_withdrawn").await;
    assert_eq!(withdrawn.user_id, Some(w.rex.id));
    // A withdrawn request leaves a plain draft (the bar shows no headline for it).
    let for_rex = bar(&app, &w.rex, &draft).await;
    assert_eq!(for_rex["approval"]["state"], "withdrawn");
    assert_eq!(for_rex["canRequest"], true);

    // Nothing left to withdraw.
    withdraw(&app, &w.rex, &draft)
        .await
        .assert_invalid_in("approval", &["approval"]);

    Ok(())
}

#[laravel::test]
async fn a_step_on_a_stale_page_is_refused(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.rex).await;

    // The page showed an older version: Request approval is refused.
    let shown = version(&draft).await;
    let mut changed_meanwhile = reload(&draft).await;
    audit::transaction(async || {
        update!(changed_meanwhile {
            reason: Some("Changed meanwhile"),
            updated_at: laravel::now().timestamp(),
        })
        .await
    })
    .await?;
    assert_ne!(shown.1, Approvable::version(&reload(&draft).await));
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.rex)
        .from(&page_url(&draft))
        .form([shown])
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);

    // Asked, withdrawn and asked again: Approve from the first request's page is refused.
    request(&app, &w.rex, &draft).await;
    let first = seen(&draft).await;
    withdraw(&app, &w.rex, &draft).await.assert_redirect();
    request(&app, &w.rex, &draft).await;
    app.put(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .from(&page_url(&draft))
        .form([first.clone(), ("decision", "approve".to_owned())])
        .await
        .assert_invalid_in("approval", &["approval"]);
    app.delete(approval_url("alpha", &draft))
        .acting_as(&w.rex)
        .from(&page_url(&draft))
        .form([first])
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);

    Ok(())
}

#[laravel::test]
async fn a_waiting_requisitions_lines_cannot_be_edited(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;

    let mut body = saved_form(&draft).await?;
    body["lines"][0]["quantity"] = json!("9");
    app.put(page_url(&draft))
        .acting_as(&w.rex)
        .json(body)
        .await
        .assert_invalid(&["state"]);
    let line = RequisitionLine::query()
        .filter(RequisitionLine::requisition_id.eq(draft.id))
        .first_or_fail()
        .await?;
    assert_eq!(line.quantity, "5".parse::<Decimal>().expect("a quantity"));

    // Approve and Request approval need a draft; a requisition without lines can't go.
    submit(&app, &w.ana, &draft)
        .await
        .assert_invalid_in("approval", &["approval"]);
    let empty = requisition(&w.s.alpha, &w.rex, Vec::new()).await?;
    let response = submit(&app, &w.ana, &empty).await;
    response.assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&empty).await.state, RequisitionState::Draft);

    Ok(())
}

// --- Super admins, nobody to ask --------------------------------------------------------------

#[laravel::test]
async fn a_super_admin_may_decide_but_is_never_asked(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let sam =
        create!(User::factory() { name: "Sam Super", email: "sam@req-approvals.test", is_super_admin: true }).await?;
    let draft = w.draft(&w.rex).await;

    // Picking the super admin is refused: they aren't offered.
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.rex)
        .from(&page_url(&draft))
        .form([version(&draft).await, ("approver_id", sam.id.to_string())])
        .await
        .assert_invalid_in("approval", &["approver_id"]);
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);

    request(&app, &w.rex, &draft).await;
    assert!(notifications_of(&sam).await?.is_empty());
    let eligible =
        approvals::eligible_approvers(&w.s.alpha, &reload(&draft).await, &Decimal::default(), Some(w.rex.id)).await?;
    assert!(eligible.iter().all(|user| user.id != sam.id));

    let for_sam = bar(&app, &sam, &draft).await;
    assert_eq!(for_sam["canDecide"], true);
    assert_eq!(for_sam["canRefuse"], true);
    approve(&app, &sam, &draft).await.assert_redirect();
    let approved = reload(&draft).await;
    assert_eq!(approved.state, RequisitionState::Approved);
    assert_eq!(approval_of(&approved).await.decided_by, Some(sam.id));
    let to_rex = notifications_of(&w.rex).await?;
    assert_eq!(to_rex.len(), 1);
    assert_eq!(to_rex[0].actor_id, Some(sam.id));

    Ok(())
}

#[laravel::test]
async fn nobody_to_ask_names_the_requisition_not_an_amount(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Beta has someone who asks for stock and nobody who approves requisitions.
    let kim = member_in(&s.beta, "Kim Keeper", "kim@req-approvals.test", &["inventory_user"]).await?;
    let nut = product(&s.beta, "Hex nut M8", "NUT-M8").await?;
    let draft = requisition(&s.beta, &kim, vec![req_line(&nut, "2")]).await?;

    app.post(approval_url("beta", &draft))
        .acting_as(&kim)
        .from(&format!("/beta/requisitions/{}", draft.id))
        .form([version(&draft).await])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash(
            "toast",
            format!(
                "Approval requested for {}. Nobody in Beta can approve requisitions.",
                draft.number
            ),
        );
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);

    Ok(())
}

// --- Notifications and their redaction --------------------------------------------------------

#[laravel::test]
async fn notifications_are_redacted_without_requisitions_view(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;

    // Ana loses `requisitions:view`: her request line names nothing.
    override_access(&w.s.alpha, &w.ana, &[(Permission::RequisitionsView, false)]).await?;
    let lines = bell(&app, &w.ana).await;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["kind"], "approval_requested");
    assert_eq!(lines[0]["recordType"], "requisition");
    assert_eq!(lines[0]["label"], Value::Null);
    assert_eq!(lines[0]["data"], json!({}));
    assert!(!lines[0].to_string().contains(&draft.number));

    // Ria refuses: Rex reads her reason; Rae, who then loses view, reads only the decision.
    refuse(&app, &w.ria, &draft, "Secret reason").await.assert_redirect();
    let decided = bell(&app, &w.rex).await;
    assert_eq!(decided[0]["label"], json!(draft.number));
    assert_eq!(decided[0]["data"]["reason"], "Secret reason");
    let rex_too = member_in(
        &w.s.alpha,
        "Rae Requester",
        "rae@req-approvals.test",
        &["inventory_user"],
    )
    .await?;
    let second = w.draft(&rex_too).await;
    request(&app, &rex_too, &second).await;
    refuse(&app, &w.ria, &second, "Secret reason").await.assert_redirect();
    override_access(&w.s.alpha, &rex_too, &[(Permission::RequisitionsView, false)]).await?;
    let hidden = bell(&app, &rex_too).await;
    assert_eq!(hidden.len(), 1);
    assert_eq!(hidden[0]["decision"], "refused");
    assert_eq!(hidden[0]["label"], Value::Null);
    assert_eq!(hidden[0]["data"], json!({}));
    assert!(!hidden[0].to_string().contains("Secret"));
    assert!(!hidden[0].to_string().contains(&second.number));

    Ok(())
}

// --- Isolation and permissions ----------------------------------------------------------------

#[laravel::test]
async fn betas_approval_routes_are_out_of_reach_from_alpha(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let nut = product(&w.s.beta, "Hex nut M8", "NUT-M8").await?;
    let betas = requisition(&w.s.beta, &w.bea, vec![req_line(&nut, "2")]).await?;

    // Through Alpha's URL it isn't Alpha's: 404.
    for response in [
        app.post(approval_url("alpha", &betas))
            .acting_as(&w.ana)
            .form([version(&betas).await])
            .await,
        app.put(approval_url("alpha", &betas))
            .acting_as(&w.ana)
            .form([seen(&betas).await, ("decision", "approve".to_owned())])
            .await,
        app.delete(approval_url("alpha", &betas))
            .acting_as(&w.ana)
            .form([seen(&betas).await])
            .await,
    ] {
        assert_eq!(response.status().as_u16(), 404, "{}", response.text());
    }
    // Through Beta's URL Ana isn't a member.
    for response in [
        app.post(approval_url("beta", &betas))
            .acting_as(&w.ana)
            .form([version(&betas).await])
            .await,
        app.put(approval_url("beta", &betas))
            .acting_as(&w.ana)
            .form([seen(&betas).await, ("decision", "approve".to_owned())])
            .await,
        app.delete(approval_url("beta", &betas))
            .acting_as(&w.ana)
            .form([seen(&betas).await])
            .await,
    ] {
        let status = response.status().as_u16();
        assert!(status == 403 || status == 404, "got {status}");
    }
    assert_cannot_reach(
        &app,
        &w.ana,
        &format!("/alpha/approvers?type=requisition&id={}", betas.id),
    )
    .await;
    assert_cannot_reach(
        &app,
        &w.ana,
        &format!("/beta/approvers?type=requisition&id={}", betas.id),
    )
    .await;
    assert_eq!(reload(&betas).await.state, RequisitionState::Draft);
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
async fn an_approver_in_both_companies_is_asked_and_decides_in_each(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    // Ana also manages purchasing in Beta.
    join(&w.s.beta, &w.ana).await?;
    put_in_groups(&w.s.beta, &w.ana, &["purchase_manager"]).await?;
    let kim = member_in(&w.s.beta, "Kim Keeper", "kim@req-approvals.test", &["inventory_user"]).await?;
    let nut = product(&w.s.beta, "Hex nut M8", "NUT-M8").await?;
    let betas = requisition(&w.s.beta, &kim, vec![req_line(&nut, "2")]).await?;
    let alphas = w.draft(&w.rex).await;

    request(&app, &w.rex, &alphas).await;
    app.post(approval_url("beta", &betas))
        .acting_as(&kim)
        .from(&format!("/beta/requisitions/{}", betas.id))
        .form([version(&betas).await])
        .await
        .assert_redirect();
    assert_eq!(reload(&betas).await.state, RequisitionState::ToApprove);

    // One request in each company, each in its own company; Bea is asked only for Beta's.
    let to_ana = notifications_of(&w.ana).await?;
    let companies: Vec<i64> = to_ana.iter().map(|n| n.company_id).collect();
    assert_eq!(companies, [w.s.alpha.id, w.s.beta.id]);
    let to_bea = notifications_of(&w.bea).await?;
    assert_eq!(to_bea.len(), 1);
    assert_eq!(to_bea[0].company_id, w.s.beta.id);

    // Beta's request decided through Alpha's URL is 404; through Beta's it goes.
    app.put(approval_url("alpha", &betas))
        .acting_as(&w.ana)
        .form([seen(&betas).await, ("decision", "approve".to_owned())])
        .await
        .assert_not_found();
    app.put(approval_url("beta", &betas))
        .acting_as(&w.ana)
        .from(&format!("/beta/requisitions/{}", betas.id))
        .form([seen(&betas).await, ("decision", "approve".to_owned())])
        .await
        .assert_redirect();
    assert_eq!(reload(&betas).await.state, RequisitionState::Approved);
    assert_eq!(reload(&alphas).await.state, RequisitionState::ToApprove);

    Ok(())
}

#[laravel::test]
async fn a_viewer_can_take_no_step(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.rex).await;
    let waiting = w.draft(&w.rex).await;
    request(&app, &w.rex, &waiting).await;

    submit(&app, &w.vic, &draft).await.assert_forbidden();
    approve(&app, &w.vic, &waiting).await.assert_forbidden();
    refuse(&app, &w.vic, &waiting, "No").await.assert_forbidden();
    withdraw(&app, &w.vic, &waiting).await.assert_forbidden();
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);
    assert_eq!(reload(&waiting).await.state, RequisitionState::ToApprove);

    let seen = bar(&app, &w.vic, &waiting).await;
    for key in ["canApprove", "canRequest", "canDecide", "canRefuse", "canWithdraw"] {
        assert_eq!(seen[key], false, "{key}");
    }

    Ok(())
}

#[laravel::test]
async fn a_member_without_view_is_refused_before_the_form_is_read(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let outsider = member_in(&w.s.alpha, "Otto Outsider", "otto@req-approvals.test", &[]).await?;
    let draft = w.draft(&w.rex).await;

    app.post(approval_url("alpha", &draft))
        .acting_as(&outsider)
        .form([version(&draft).await])
        .await
        .assert_forbidden();
    app.put(approval_url("alpha", &draft))
        .acting_as(&outsider)
        .form([seen(&draft).await, ("decision", "nonsense".to_owned())])
        .await
        .assert_forbidden();
    app.delete(approval_url("alpha", &draft))
        .acting_as(&outsider)
        .form([seen(&draft).await])
        .await
        .assert_forbidden();
    assert_cannot_reach(
        &app,
        &outsider,
        &format!("/alpha/approvers?type=requisition&id={}", draft.id),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn someone_who_only_edits_may_withdraw_but_not_decide(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.dana).await;
    request(&app, &w.dana, &draft).await;

    // Rex (Inventory: User: view, create, edit) may withdraw anyone's request but not decide.
    approve(&app, &w.rex, &draft).await.assert_forbidden();
    refuse(&app, &w.rex, &draft, "No").await.assert_forbidden();
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);
    withdraw(&app, &w.rex, &draft).await.assert_redirect();
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);

    Ok(())
}

#[laravel::test]
async fn the_thirty_first_step_in_a_minute_is_refused(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let empty = requisition(&w.s.alpha, &w.ana, Vec::new()).await?;

    app.freeze_time();
    for _ in 0..30 {
        submit(&app, &w.ana, &empty)
            .await
            .assert_invalid_in("approval", &["approval"]);
    }
    withdraw(&app, &w.ana, &empty).await.assert_status(429);

    Ok(())
}

// --- History ----------------------------------------------------------------------------------

#[laravel::test]
async fn each_step_writes_its_history_entry(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let draft = w.draft(&w.rex).await;

    request(&app, &w.rex, &draft).await;
    withdraw(&app, &w.rex, &draft).await.assert_redirect();
    request(&app, &w.rex, &draft).await;
    refuse(&app, &w.ana, &draft, "Not now").await.assert_redirect();
    request(&app, &w.rex, &draft).await;
    approve(&app, &w.ana, &draft).await.assert_redirect();

    let steps: Vec<String> = events(&draft)
        .await
        .into_iter()
        .filter(|event| event.starts_with("requisition."))
        .collect();
    assert_eq!(
        steps,
        [
            "requisition.approval_requested",
            "requisition.approval_withdrawn",
            "requisition.approval_requested",
            "requisition.refused",
            "requisition.approval_requested",
            "requisition.approved",
        ]
    );
    // The requisition page's History shows them.
    let history = page_history(&app, &w.ana, page_url(&draft)).await;
    let shown: Vec<&str> = history.iter().filter_map(|entry| entry["event"].as_str()).collect();
    for event in &steps {
        assert!(shown.contains(&event.as_str()), "{event} in {shown:?}");
    }

    Ok(())
}
