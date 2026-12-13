//! Sprint 17 slice A3, edge cases: steps on pages gone stale (after a refusal, an approval, a
//! second approve, Back to draft or Cancel), tampered request ids, one user per permission case,
//! approvers in two companies, notifications once view is lost, failed steps writing no history,
//! and Waiting for me after a refusal or a withdrawal.

use crate::support::{
    TwoCompanies, entries, join, member_in, notifications_of, override_access, page_history, product, put_in_groups,
    req_line, requisition, supplier, two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::models::{
    Approval, ApprovalState, AuditLog, Company, Group, GroupUser, NotificationKind, Partner, Product, Requisition,
    RequisitionState, User,
};
use laravel::model::{create, joined, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Alpha and Beta. In Alpha: Ana (Purchase: Manager), Rex (Inventory: User: asks for stock),
/// Acme Supply and a Hex bolt M8.
struct World {
    s: TwoCompanies,
    ana: User,
    rex: User,
    acme: Partner,
    bolt: Product,
}

async fn world() -> laravel::Result<World> {
    let s = two_companies().await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@req-edges.test", &["purchase_manager"]).await?;
    let rex = member_in(&s.alpha, "Rex Requester", "rex@req-edges.test", &["inventory_user"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    Ok(World {
        s,
        ana,
        rex,
        acme,
        bolt,
    })
}

impl World {
    async fn draft(&self, by: &User) -> Requisition {
        requisition(&self.s.alpha, by, vec![req_line(&self.bolt, "5").from(&self.acme)])
            .await
            .expect("a requisition")
    }

    /// A new member of Alpha in a new group holding exactly `permissions`.
    async fn member_with(&self, name: &str, email: &str, permissions: &[Permission]) -> User {
        let user = member_in(&self.s.alpha, name, email, &[]).await.expect("a member");
        in_new_group(&self.s.alpha, &user, &format!("{name}'s group"), permissions)
            .await
            .expect("a group");
        user
    }
}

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

fn page_url(code: &str, requisition: &Requisition) -> String {
    format!("/{code}/requisitions/{}", requisition.id)
}

fn approval_url(code: &str, requisition: &Requisition) -> String {
    format!("/{code}/requisitions/{}/approval", requisition.id)
}

async fn reload(requisition: &Requisition) -> Requisition {
    Requisition::find_or_fail(requisition.id)
        .await
        .expect("the requisition")
}

async fn version(requisition: &Requisition) -> (&'static str, String) {
    (
        "version",
        app::approvals::Approvable::version(&reload(requisition).await),
    )
}

/// The open request the page showed, read now.
async fn seen(requisition: &Requisition) -> (&'static str, String) {
    (
        "approval_id",
        reload(requisition).await.approval_id.unwrap_or(0).to_string(),
    )
}

async fn submit_in(app: &Application, code: &str, user: &User, requisition: &Requisition) -> TestResponse {
    app.post(approval_url(code, requisition))
        .acting_as(user)
        .from(&page_url(code, requisition))
        .form([version(requisition).await])
        .await
}

async fn submit(app: &Application, user: &User, requisition: &Requisition) -> TestResponse {
    submit_in(app, "alpha", user, requisition).await
}

async fn request(app: &Application, user: &User, requisition: &Requisition) {
    submit(app, user, requisition).await.assert_redirect();
    assert_eq!(reload(requisition).await.state, RequisitionState::ToApprove);
}

/// Approve with the request id `shown` (what an old page holds).
async fn approve_seen(app: &Application, user: &User, requisition: &Requisition, shown: &str) -> TestResponse {
    app.put(approval_url("alpha", requisition))
        .acting_as(user)
        .from(&page_url("alpha", requisition))
        .form([("approval_id", shown.to_owned()), ("decision", "approve".to_owned())])
        .await
}

async fn refuse_seen(
    app: &Application,
    user: &User,
    requisition: &Requisition,
    shown: &str,
    reason: &str,
) -> TestResponse {
    app.put(approval_url("alpha", requisition))
        .acting_as(user)
        .from(&page_url("alpha", requisition))
        .form([
            ("approval_id", shown.to_owned()),
            ("decision", "refuse".to_owned()),
            ("decision_note", reason.to_owned()),
        ])
        .await
}

async fn withdraw_seen(app: &Application, user: &User, requisition: &Requisition, shown: &str) -> TestResponse {
    app.delete(approval_url("alpha", requisition))
        .acting_as(user)
        .from(&page_url("alpha", requisition))
        .form([("approval_id", shown.to_owned())])
        .await
}

async fn shown(requisition: &Requisition) -> String {
    seen(requisition).await.1
}

async fn all_entries(requisition: &Requisition) -> Vec<AuditLog> {
    entries(Requisition::RECORD_TYPE, requisition.id)
        .await
        .expect("entries")
}

async fn events(requisition: &Requisition) -> Vec<String> {
    all_entries(requisition)
        .await
        .into_iter()
        .map(|entry| entry.event)
        .collect()
}

async fn bar(app: &Application, user: &User, requisition: &Requisition) -> Value {
    let response = app.get(page_url("alpha", requisition)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("approval").cloned().unwrap_or(Value::Null)
}

fn no_step(bar: &Value) -> bool {
    ["canApprove", "canRequest", "canDecide", "canRefuse", "canWithdraw"]
        .iter()
        .all(|key| bar[*key] == false)
}

/// The ids on `user`'s requisitions list with this query.
async fn listed(app: &Application, user: &User, query: &str) -> Vec<i64> {
    let response = app.get(format!("/alpha/requisitions?{query}")).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("requisitions")
        .and_then(|list| list["data"].as_array().cloned())
        .expect("a list")
        .iter()
        .filter_map(|row| row["id"].as_i64())
        .collect()
}

// --- Stale pages --------------------------------------------------------------------------------

#[laravel::test]
async fn approving_after_a_refusal_is_refused_and_writes_nothing(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let dana = w
        .member_with(
            "Dana Lim",
            "dana@req-edges.test",
            &[Permission::RequisitionsView, Permission::RequisitionsApprove],
        )
        .await;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;
    let old = shown(&draft).await;

    refuse_seen(&app, &w.ana, &draft, &old, "Not this month")
        .await
        .assert_redirect();
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);
    let before = events(&draft).await;

    // Dana's page still shows the open request: her Approve is refused, the draft stays.
    approve_seen(&app, &dana, &draft, &old)
        .await
        .assert_invalid_in("approval", &["approval"]);
    // A second refusal from an old page too.
    refuse_seen(&app, &w.ana, &draft, &old, "Again")
        .await
        .assert_invalid_in("approval", &["approval"]);
    let back = reload(&draft).await;
    assert_eq!(back.state, RequisitionState::Draft);
    assert!(back.approved_at.is_none());
    let approval = Approval::find_or_fail(back.approval_id.expect("the refused request")).await?;
    assert_eq!(approval.state, ApprovalState::Refused);
    assert_eq!(approval.decided_by, Some(w.ana.id));
    assert_eq!(events(&draft).await, before, "a refused step writes no history");
    // Rex heard about it once.
    let decided: Vec<_> = notifications_of(&w.rex)
        .await?
        .into_iter()
        .filter(|n| n.kind == NotificationKind::ApprovalDecided)
        .collect();
    assert_eq!(decided.len(), 1);

    Ok(())
}

#[laravel::test]
async fn withdrawing_after_an_approval_is_refused(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;
    let old = shown(&draft).await;
    approve_seen(&app, &w.ana, &draft, &old).await.assert_redirect();
    let before = events(&draft).await;

    // Rex asked for it and still edits: the approval stands.
    withdraw_seen(&app, &w.rex, &draft, &old)
        .await
        .assert_invalid_in("approval", &["approval"]);
    let approved = reload(&draft).await;
    assert_eq!(approved.state, RequisitionState::Approved);
    assert!(approved.approved_at.is_some());
    assert_eq!(
        Approval::find_or_fail(approved.approval_id.expect("an approval"))
            .await?
            .state,
        ApprovalState::Approved
    );
    assert_eq!(events(&draft).await, before);

    // Nobody can take a step on it from the bar.
    for user in [&w.ana, &w.rex] {
        let shown = bar(&app, user, &draft).await;
        assert!(no_step(&shown), "{}: {shown}", user.name);
        assert_eq!(shown["approval"]["state"], "approved");
    }

    Ok(())
}

#[laravel::test]
async fn a_second_approve_is_refused_and_writes_one_entry(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ben = w
        .member_with(
            "Ben Cruz",
            "ben@req-edges.test",
            &[Permission::RequisitionsView, Permission::RequisitionsApprove],
        )
        .await;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;
    let old = shown(&draft).await;

    approve_seen(&app, &w.ana, &draft, &old).await.assert_redirect();
    // The same page sent twice, and a second approver on the same page.
    approve_seen(&app, &w.ana, &draft, &old)
        .await
        .assert_invalid_in("approval", &["approval"]);
    approve_seen(&app, &ben, &draft, &old)
        .await
        .assert_invalid_in("approval", &["approval"]);
    // Approve at once on the approved requisition (Ana's draft page with an old version).
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.ana)
        .from(&page_url("alpha", &draft))
        .form([version(&draft).await])
        .await
        .assert_invalid_in("approval", &["approval"]);

    let approved = reload(&draft).await;
    assert_eq!(approved.state, RequisitionState::Approved);
    assert_eq!(
        Approval::find_or_fail(approved.approval_id.expect("an approval"))
            .await?
            .decided_by,
        Some(w.ana.id)
    );
    let approvals: Vec<String> = events(&draft)
        .await
        .into_iter()
        .filter(|event| event == "requisition.approved")
        .collect();
    assert_eq!(approvals.len(), 1);
    let to_rex = notifications_of(&w.rex).await?;
    assert_eq!(to_rex.len(), 1, "one decision notification");
    assert_eq!(
        Approval::query()
            .filter(Approval::record_type.eq(app::records::RecordType::Requisition) & Approval::record_id.eq(draft.id))
            .count()
            .await?,
        1
    );

    Ok(())
}

#[laravel::test]
async fn a_decision_after_back_to_draft_is_refused(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;
    let first = shown(&draft).await;

    // Back to draft is refused on a waiting one: withdraw instead.
    app.post(format!("/alpha/requisitions/{}/draft", draft.id))
        .acting_as(&w.rex)
        .json(json!({}))
        .await
        .assert_invalid(&["state"]);
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);

    approve_seen(&app, &w.ana, &draft, &first).await.assert_redirect();
    app.post(format!("/alpha/requisitions/{}/draft", draft.id))
        .acting_as(&w.rex)
        .json(json!({}))
        .await
        .assert_redirect();
    let reset = reload(&draft).await;
    assert_eq!(reset.state, RequisitionState::Draft);
    assert_eq!(reset.approval_id, None);
    assert!(reset.approved_at.is_none());

    // The old page's Approve, Refuse and Withdraw are refused.
    approve_seen(&app, &w.ana, &draft, &first)
        .await
        .assert_invalid_in("approval", &["approval"]);
    refuse_seen(&app, &w.ana, &draft, &first, "No")
        .await
        .assert_invalid_in("approval", &["approval"]);
    withdraw_seen(&app, &w.rex, &draft, &first)
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);

    // Asked again: a new request, and the first one's page still can't decide it.
    request(&app, &w.rex, &draft).await;
    let second = shown(&draft).await;
    assert_ne!(first, second);
    approve_seen(&app, &w.ana, &draft, &first)
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);
    approve_seen(&app, &w.ana, &draft, &second).await.assert_redirect();
    assert_eq!(reload(&draft).await.state, RequisitionState::Approved);

    Ok(())
}

#[laravel::test]
async fn a_decision_after_cancel_is_refused(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;
    let old = shown(&draft).await;
    assert_eq!(notifications_of(&w.ana).await?.len(), 1);

    app.post(format!("/alpha/requisitions/{}/cancellation", draft.id))
        .acting_as(&w.ana)
        .json(json!({ "reason": "Ordered elsewhere" }))
        .await
        .assert_redirect();
    let cancelled = reload(&draft).await;
    assert_eq!(cancelled.state, RequisitionState::Cancelled);
    let approval = Approval::find_or_fail(old.parse::<i64>().expect("an id")).await?;
    assert_eq!(approval.state, ApprovalState::Withdrawn);
    // Ana's request notification is settled.
    assert!(notifications_of(&w.ana).await?.iter().all(|n| n.read_at.is_some()));
    let before = events(&draft).await;

    approve_seen(&app, &w.ana, &draft, &old)
        .await
        .assert_invalid_in("approval", &["approval"]);
    refuse_seen(&app, &w.ana, &draft, &old, "No")
        .await
        .assert_invalid_in("approval", &["approval"]);
    withdraw_seen(&app, &w.rex, &draft, &old)
        .await
        .assert_invalid_in("approval", &["approval"]);
    submit(&app, &w.ana, &draft)
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&draft).await.state, RequisitionState::Cancelled);
    assert_eq!(events(&draft).await, before);
    for user in [&w.ana, &w.rex] {
        assert!(no_step(&bar(&app, user, &draft).await), "{}", user.name);
    }
    // Not waiting for anyone any more.
    assert!(listed(&app, &w.ana, "waiting_for_me=1").await.is_empty());

    Ok(())
}

// --- Tampered ids ---------------------------------------------------------------------------------

#[laravel::test]
async fn another_requisitions_request_id_is_refused(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let first = w.draft(&w.rex).await;
    let second = w.draft(&w.rex).await;
    request(&app, &w.rex, &first).await;
    request(&app, &w.rex, &second).await;
    let seconds = shown(&second).await;

    // The first requisition with the second's open request: refused, both stay waiting.
    approve_seen(&app, &w.ana, &first, &seconds)
        .await
        .assert_invalid_in("approval", &["approval"]);
    refuse_seen(&app, &w.ana, &first, &seconds, "No")
        .await
        .assert_invalid_in("approval", &["approval"]);
    withdraw_seen(&app, &w.rex, &first, &seconds)
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&first).await.state, RequisitionState::ToApprove);
    assert_eq!(reload(&second).await.state, RequisitionState::ToApprove);

    // Beta's open request on Alpha's requisition: refused too.
    let bea = member_in(&w.s.beta, "Bea Boss", "bea@req-edges.test", &["purchase_manager"]).await?;
    let nut = product(&w.s.beta, "Hex nut M8", "NUT-M8").await?;
    let betas = requisition(&w.s.beta, &bea, vec![req_line(&nut, "2")]).await?;
    let kim = member_in(&w.s.beta, "Kim Keeper", "kim@req-edges.test", &["inventory_user"]).await?;
    let mut betas_row = reload(&betas).await;
    audit::transaction(async || {
        update!(betas_row {
            created_by: Some(kim.id),
            editor_ids: laravel::db::Json(vec![kim.id]),
        })
        .await
    })
    .await?;
    submit_in(&app, "beta", &kim, &betas).await.assert_redirect();
    let betas_request = shown(&betas).await;
    approve_seen(&app, &w.ana, &first, &betas_request)
        .await
        .assert_invalid_in("approval", &["approval"]);
    assert_eq!(reload(&first).await.state, RequisitionState::ToApprove);
    assert_eq!(reload(&betas).await.state, RequisitionState::ToApprove);

    // Wrong types never reach the engine.
    for bad in ["abc", "1.5", ""] {
        approve_seen(&app, &w.ana, &first, bad)
            .await
            .assert_invalid_in("approval", &["approval_id"]);
    }
    app.put(approval_url("alpha", &first))
        .acting_as(&w.ana)
        .from(&page_url("alpha", &first))
        .form([seen(&first).await, ("decision", "maybe".to_owned())])
        .await
        .assert_invalid_in("approval", &["decision"]);
    assert_eq!(reload(&first).await.state, RequisitionState::ToApprove);

    Ok(())
}

#[laravel::test]
async fn picking_someone_who_only_refuses_or_another_companys_member_is_refused(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    let ria = w
        .member_with(
            "Ria Refuser",
            "ria@req-edges.test",
            &[Permission::RequisitionsView, Permission::RequisitionsReject],
        )
        .await;
    let bea = member_in(&w.s.beta, "Bea Boss", "bea@req-edges.test", &["purchase_manager"]).await?;
    let draft = w.draft(&w.rex).await;

    for picked in [ria.id, bea.id, w.rex.id, 999_999_999] {
        app.post(approval_url("alpha", &draft))
            .acting_as(&w.rex)
            .from(&page_url("alpha", &draft))
            .form([version(&draft).await, ("approver_id", picked.to_string())])
            .await
            .assert_invalid_in("approval", &["approver_id"]);
    }
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);
    assert!(
        events(&draft)
            .await
            .iter()
            .all(|event| !event.starts_with("requisition."))
    );

    // Picking Ana asks only her.
    let dana = w
        .member_with(
            "Dana Lim",
            "dana@req-edges.test",
            &[Permission::RequisitionsView, Permission::RequisitionsApprove],
        )
        .await;
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.rex)
        .from(&page_url("alpha", &draft))
        .form([version(&draft).await, ("approver_id", w.ana.id.to_string())])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash(
            "toast",
            format!("Approval requested for {} from Ana Reyes.", draft.number),
        );
    assert_eq!(notifications_of(&w.ana).await?.len(), 1);
    assert!(notifications_of(&dana).await?.is_empty());
    assert!(notifications_of(&ria).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_request_note_with_a_bidi_override_or_too_long_is_refused(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.draft(&w.rex).await;

    for note in ["Order \u{202E}now".to_owned(), "x".repeat(501)] {
        app.post(approval_url("alpha", &draft))
            .acting_as(&w.rex)
            .from(&page_url("alpha", &draft))
            .form([version(&draft).await, ("note", note)])
            .await
            .assert_invalid_in("approval", &["note"]);
    }
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);
    assert!(
        events(&draft)
            .await
            .iter()
            .all(|event| !event.starts_with("requisition."))
    );

    request(&app, &w.rex, &draft).await;
    let old = shown(&draft).await;
    for reason in ["No \u{202E}way".to_owned(), "y".repeat(501)] {
        refuse_seen(&app, &w.ana, &draft, &old, &reason)
            .await
            .assert_invalid_in("approval", &["decision_note"]);
    }
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);
    assert!(!events(&draft).await.contains(&"requisition.refused".to_owned()));

    Ok(())
}

// --- One user per permission case ------------------------------------------------------------------

#[laravel::test]
async fn someone_who_only_edits_requests_approval_and_never_decides(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let eve = w
        .member_with(
            "Eve Editor",
            "eve@req-edges.test",
            &[Permission::RequisitionsView, Permission::RequisitionsEdit],
        )
        .await;
    let rexs = w.draft(&w.rex).await;

    // Not hers, but she can't approve: her Approve is Request approval.
    let shown_bar = bar(&app, &eve, &rexs).await;
    assert_eq!(shown_bar["canApprove"], false);
    assert_eq!(shown_bar["canRequest"], true);
    request(&app, &eve, &rexs).await;
    let approval = Approval::find_or_fail(reload(&rexs).await.approval_id.expect("an approval")).await?;
    assert_eq!(approval.requested_by, Some(eve.id));

    let old = shown(&rexs).await;
    approve_seen(&app, &eve, &rexs, &old).await.assert_forbidden();
    refuse_seen(&app, &eve, &rexs, &old, "No").await.assert_forbidden();
    assert_eq!(reload(&rexs).await.state, RequisitionState::ToApprove);
    withdraw_seen(&app, &eve, &rexs, &old).await.assert_redirect();
    assert_eq!(reload(&rexs).await.state, RequisitionState::Draft);

    Ok(())
}

#[laravel::test]
async fn someone_who_only_refuses_can_neither_approve_nor_request(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ria = w
        .member_with(
            "Ria Refuser",
            "ria@req-edges.test",
            &[Permission::RequisitionsView, Permission::RequisitionsReject],
        )
        .await;
    let draft = w.draft(&w.rex).await;

    let shown_bar = bar(&app, &ria, &draft).await;
    assert!(no_step(&shown_bar), "{shown_bar}");
    submit(&app, &ria, &draft).await.assert_forbidden();
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);

    // Not asked, not waiting for her, but she may refuse.
    request(&app, &w.rex, &draft).await;
    assert!(notifications_of(&ria).await?.is_empty());
    assert!(listed(&app, &ria, "waiting_for_me=1").await.is_empty());
    assert_eq!(listed(&app, &ria, "to_approve=1").await, [draft.id]);
    let old = shown(&draft).await;
    withdraw_seen(&app, &ria, &draft, &old).await.assert_forbidden();
    refuse_seen(&app, &ria, &draft, &old, "Too many")
        .await
        .assert_redirect();
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);

    Ok(())
}

#[laravel::test]
async fn approve_without_view_is_refused(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let blind = w
        .member_with(
            "Bo Blind",
            "bo@req-edges.test",
            &[
                Permission::RequisitionsApprove,
                Permission::RequisitionsApproveOwn,
                Permission::RequisitionsReject,
            ],
        )
        .await;
    let draft = w.draft(&w.rex).await;
    submit(&app, &blind, &draft).await.assert_forbidden();
    request(&app, &w.rex, &draft).await;
    assert!(notifications_of(&blind).await?.is_empty());
    let old = shown(&draft).await;
    approve_seen(&app, &blind, &draft, &old).await.assert_forbidden();
    refuse_seen(&app, &blind, &draft, &old, "No").await.assert_forbidden();
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);

    Ok(())
}

#[laravel::test]
async fn approve_without_approve_own_approves_others_and_asks_for_its_own(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let dana = w
        .member_with(
            "Dana Lim",
            "dana@req-edges.test",
            &[
                Permission::RequisitionsView,
                Permission::RequisitionsCreate,
                Permission::RequisitionsEdit,
                Permission::RequisitionsApprove,
            ],
        )
        .await;

    let rexs = w.draft(&w.rex).await;
    submit(&app, &dana, &rexs).await.assert_redirect();
    assert_eq!(reload(&rexs).await.state, RequisitionState::Approved);

    let hers = w.draft(&dana).await;
    submit(&app, &dana, &hers).await.assert_redirect();
    assert_eq!(reload(&hers).await.state, RequisitionState::ToApprove, "her own waits");
    // Waiting for me never lists her own request.
    assert!(!listed(&app, &dana, "waiting_for_me=1").await.contains(&hers.id));
    assert_eq!(listed(&app, &w.ana, "waiting_for_me=1").await, [hers.id]);

    Ok(())
}

#[laravel::test]
async fn a_super_admin_approves_their_own_at_once(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let sam = create!(User::factory() { name: "Sam Super", email: "sam@req-edges.test", is_super_admin: true }).await?;
    let his = w.draft(&sam).await;

    let shown_bar = bar(&app, &sam, &his).await;
    assert_eq!(shown_bar["canApprove"], true);
    submit(&app, &sam, &his).await.assert_redirect();
    let approved = reload(&his).await;
    assert_eq!(approved.state, RequisitionState::Approved);
    assert!(approved.editor_ids.0.is_empty());

    // And refuses one he asked for himself.
    let other = w.draft(&w.rex).await;
    request(&app, &w.rex, &other).await;
    let old = shown(&other).await;
    refuse_seen(&app, &sam, &other, &old, "No budget")
        .await
        .assert_redirect();
    assert_eq!(reload(&other).await.state, RequisitionState::Draft);
    // A super admin is never waited for.
    request(&app, &w.rex, &other).await;
    assert!(notifications_of(&sam).await?.is_empty());

    Ok(())
}

// --- Two companies -------------------------------------------------------------------------------

#[laravel::test]
async fn an_approver_in_alpha_who_only_asks_in_beta_cannot_decide_betas(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // Ana approves in Alpha but is only Inventory: User in Beta.
    join(&w.s.beta, &w.ana).await?;
    put_in_groups(&w.s.beta, &w.ana, &["inventory_user"]).await?;
    let bea = member_in(&w.s.beta, "Bea Boss", "bea@req-edges.test", &["purchase_manager"]).await?;
    let kim = member_in(&w.s.beta, "Kim Keeper", "kim@req-edges.test", &["inventory_user"]).await?;
    let nut = product(&w.s.beta, "Hex nut M8", "NUT-M8").await?;
    let betas = requisition(&w.s.beta, &kim, vec![req_line(&nut, "2")]).await?;

    submit_in(&app, "beta", &kim, &betas).await.assert_redirect();
    assert!(notifications_of(&w.ana).await?.is_empty(), "Ana isn't asked in Beta");
    assert_eq!(notifications_of(&bea).await?.len(), 1);

    let old = shown(&betas).await;
    app.put(approval_url("beta", &betas))
        .acting_as(&w.ana)
        .from(&page_url("beta", &betas))
        .form([("approval_id", old.clone()), ("decision", "approve".to_owned())])
        .await
        .assert_forbidden();
    app.put(approval_url("beta", &betas))
        .acting_as(&w.ana)
        .from(&page_url("beta", &betas))
        .form([
            ("approval_id", old.clone()),
            ("decision", "refuse".to_owned()),
            ("decision_note", "No".to_owned()),
        ])
        .await
        .assert_forbidden();
    assert_eq!(reload(&betas).await.state, RequisitionState::ToApprove);
    let response = app
        .get(format!("/beta/approvers?type=requisition&id={}", betas.id))
        .acting_as(&kim)
        .await;
    response.assert_ok();
    assert_eq!(response.json(), json!([{ "id": bea.id, "name": "Bea Boss" }]));
    // Her Waiting for me in Beta is empty, in Alpha it doesn't hold Beta's.
    let response = app.get("/beta/requisitions?waiting_for_me=1").acting_as(&w.ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("requisitions").expect("a list")["data"], json!([]));

    // Ana withdraws it in Beta: she edits there (Inventory: User).
    app.delete(approval_url("beta", &betas))
        .acting_as(&w.ana)
        .from(&page_url("beta", &betas))
        .form([("approval_id", old)])
        .await
        .assert_redirect();
    assert_eq!(reload(&betas).await.state, RequisitionState::Draft);

    Ok(())
}

// --- Notifications once view is lost --------------------------------------------------------------

#[laravel::test]
async fn a_requester_who_lost_view_hears_nothing_of_the_decision(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.draft(&w.rex).await;
    request(&app, &w.rex, &draft).await;
    override_access(&w.s.alpha, &w.rex, &[(Permission::RequisitionsView, false)]).await?;

    let old = shown(&draft).await;
    approve_seen(&app, &w.ana, &draft, &old).await.assert_redirect();
    assert!(notifications_of(&w.rex).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn see_all_redacts_a_request_once_view_is_lost(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.draft(&w.rex).await;
    app.post(approval_url("alpha", &draft))
        .acting_as(&w.rex)
        .from(&page_url("alpha", &draft))
        .form([version(&draft).await, ("note", "Secret note".to_owned())])
        .await
        .assert_redirect();
    override_access(&w.s.alpha, &w.ana, &[(Permission::RequisitionsView, false)]).await?;

    // See all: the line names nothing.
    let response = app.get("/alpha/notifications").acting_as(&w.ana).await;
    let page = response.assert_ok().assert_inertia();
    let text = page.prop("notifications").expect("notifications").to_string();
    assert!(!text.contains(&draft.number), "{text}");
    assert!(!text.contains("Secret"), "{text}");
    // Opening it leads to See all, not the requisition.
    let sent = notifications_of(&w.ana).await?;
    let response = app
        .get(format!("/alpha/notifications/{}", sent[0].id))
        .acting_as(&w.ana)
        .await;
    response.assert_redirect_to("/alpha/notifications");
    // The requisition page itself is refused.
    app.get(page_url("alpha", &draft))
        .acting_as(&w.ana)
        .await
        .assert_forbidden();

    Ok(())
}

// --- History ---------------------------------------------------------------------------------------

#[laravel::test]
async fn the_whole_life_of_a_requisition_reads_in_its_history(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.draft(&w.rex).await;
    let created = all_entries(&draft).await.len();

    request(&app, &w.rex, &draft).await;
    withdraw_seen(&app, &w.rex, &draft, &shown(&draft).await)
        .await
        .assert_redirect();
    request(&app, &w.rex, &draft).await;
    // Failed steps on the way write nothing.
    refuse_seen(&app, &w.ana, &draft, &shown(&draft).await, "  ")
        .await
        .assert_invalid_in("approval", &["decision_note"]);
    approve_seen(&app, &w.rex, &draft, &shown(&draft).await)
        .await
        .assert_forbidden();
    refuse_seen(&app, &w.ana, &draft, &shown(&draft).await, "Not now")
        .await
        .assert_redirect();
    request(&app, &w.rex, &draft).await;
    approve_seen(&app, &w.ana, &draft, &shown(&draft).await)
        .await
        .assert_redirect();
    app.post(format!("/alpha/requisitions/{}/draft", draft.id))
        .acting_as(&w.rex)
        .json(json!({}))
        .await
        .assert_redirect();
    submit(&app, &w.ana, &draft).await.assert_redirect();
    app.post(format!("/alpha/requisitions/{}/cancellation", draft.id))
        .acting_as(&w.ana)
        .json(json!({ "reason": "Plans changed" }))
        .await
        .assert_redirect();

    let logs = all_entries(&draft).await;
    let steps: Vec<&str> = logs[created..].iter().map(|entry| entry.event.as_str()).collect();
    assert_eq!(
        steps,
        [
            "requisition.approval_requested",
            "requisition.approval_withdrawn",
            "requisition.approval_requested",
            "requisition.refused",
            "requisition.approval_requested",
            "requisition.approved",
            "requisition.reset_to_draft",
            "requisition.approved",
            "requisition.cancelled",
        ]
    );
    // Each names who took it; none carries an amount.
    let by: Vec<Option<i64>> = logs[created..].iter().map(|entry| entry.user_id).collect();
    assert_eq!(
        by,
        [
            Some(w.rex.id),
            Some(w.rex.id),
            Some(w.rex.id),
            Some(w.ana.id),
            Some(w.rex.id),
            Some(w.ana.id),
            Some(w.rex.id),
            Some(w.ana.id),
            Some(w.ana.id),
        ]
    );
    for entry in &logs[created..] {
        assert!(
            entry.changes.0.iter().all(|change| change.field != "Amount"),
            "{}",
            entry.event
        );
        assert_eq!(entry.company_id, Some(w.s.alpha.id));
        assert_ne!(audit::event_label(&entry.event), entry.event, "a readable label");
    }

    // The page's History shows the refusal's reason.
    let history = page_history(&app, &w.ana, page_url("alpha", &draft)).await;
    let refused = history
        .iter()
        .find(|entry| entry["event"] == "requisition.refused")
        .expect("the refusal");
    assert!(refused.to_string().contains("Not now"), "{refused}");
    // Beta's members never see it: Beta's Audit log holds nothing about it.
    assert!(
        AuditLog::query()
            .filter(AuditLog::record_type.eq(Requisition::RECORD_TYPE) & AuditLog::company_id.eq(w.s.beta.id))
            .get()
            .await?
            .is_empty()
    );

    Ok(())
}

// --- Waiting for me --------------------------------------------------------------------------------

#[laravel::test]
async fn waiting_for_me_and_to_approve_follow_refusals_and_withdrawals(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let draft = w.draft(&w.rex).await;
    let other = w.draft(&w.rex).await;

    request(&app, &w.rex, &draft).await;
    assert_eq!(listed(&app, &w.ana, "waiting_for_me=1").await, [draft.id]);
    assert_eq!(listed(&app, &w.ana, "to_approve=1").await, [draft.id]);
    // The requester isn't waited for (no approve).
    assert!(listed(&app, &w.rex, "waiting_for_me=1").await.is_empty());

    refuse_seen(&app, &w.ana, &draft, &shown(&draft).await, "Not now")
        .await
        .assert_redirect();
    assert!(listed(&app, &w.ana, "waiting_for_me=1").await.is_empty());
    assert!(listed(&app, &w.ana, "to_approve=1").await.is_empty());

    request(&app, &w.rex, &draft).await;
    request(&app, &w.rex, &other).await;
    let mut both = listed(&app, &w.ana, "waiting_for_me=1").await;
    both.sort_unstable();
    let mut expected = vec![draft.id, other.id];
    expected.sort_unstable();
    assert_eq!(both, expected);

    withdraw_seen(&app, &w.rex, &draft, &shown(&draft).await)
        .await
        .assert_redirect();
    assert_eq!(listed(&app, &w.ana, "waiting_for_me=1").await, [other.id]);
    assert_eq!(listed(&app, &w.ana, "to_approve=1").await, [other.id]);

    approve_seen(&app, &w.ana, &other, &shown(&other).await)
        .await
        .assert_redirect();
    assert!(listed(&app, &w.ana, "waiting_for_me=1").await.is_empty());

    Ok(())
}
