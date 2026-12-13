//! Sprint 17 slice A1, requisitions core, edge cases (tester): a failed save gives the REQ number
//! back, every database check, the Audit log's supplier redaction and company isolation, "own"
//! for approval, attach rules per permission, notes and viewers across companies, redacted
//! notifications and the grant migration skipping groups that already ask for stock.

use crate::support::{
    TwoCompanies, entries, group, member_in, override_access, product, put_in_groups, req_line, requisition,
    set_approval_limit, supplier, two_companies,
};
use app::access::{self, Permission};
use app::approvals::{self, Request};
use app::audit;
use app::export::Cell;
use app::http::handlers::settings::audit_exports;
use app::http::handlers::settings::audit_logs::{AuditFilters, Visible};
use app::models::{
    AuditLog, Company, GroupPermission, NotificationData, NotificationKind, Partner, Product, Requisition,
    RequisitionLine, RequisitionState, Unit, User,
};
use app::notifications;
use app::numbering;
use app::records::Target;
use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

fn at(time: &str) -> Timestamp {
    time.parse().expect("a timestamp")
}

fn check_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_check_violation(&error))
}

/// Runs one statement on the row `id` (the first argument) in a transaction it then rolls back: whether the database
/// takes it.
macro_rules! raw {
    ($row:expr, $sql:tt) => {{
        let id: i64 = $row;
        let mut tx = db::begin().await?;
        let result = db::query!(tx, $sql).statement().await.map(|_| ());
        tx.rollback().await?;
        result
    }};
}

struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    Ok(Setup { s, acme, bolt })
}

async fn first_line(requisition: &Requisition) -> laravel::Result<RequisitionLine> {
    RequisitionLine::query()
        .filter(RequisitionLine::requisition_id.eq(requisition.id))
        .order_by(RequisitionLine::position)
        .first_or_fail()
        .await
}

// ---------------------------------------------------------------------------------------------
// Numbers
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_failed_save_gives_the_requisition_number_back(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let Setup { s, bolt, .. } = setup().await?;

    let failed = audit::transaction(async || {
        let number = numbering::next(&s.alpha, Requisition::NUMBER_CODE).await?;
        create!(Requisition {
            company_id: s.alpha.id,
            number: number,
        })
        .await?;
        Err::<(), _>(laravel::abort(422))
    })
    .await;
    assert!(failed.is_err());
    assert_eq!(Requisition::query().count().await?, 0);
    assert_eq!(numbering::peek_document(&s.alpha, "REQ").await?, "REQ2600001");

    let first = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1")]).await?;
    assert_eq!(first.number, "REQ2600001");
    // Alpha's counter never moves Beta's.
    assert_eq!(numbering::peek_document(&s.beta, "REQ").await?, "REQ2600001");
    let second = requisition(&s.alpha, &s.alpha_user, vec![]).await?;
    assert_eq!(second.number, "REQ2600002");
    let beta = requisition(&s.beta, &s.beta_user, vec![]).await?;
    assert_eq!(beta.number, "REQ2600001");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Database checks
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn every_requisition_check_refuses_a_bad_row(_app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    let draft = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1")]).await?;
    let id = draft.id;

    // An unknown state.
    assert!(check_violation(raw!(
        id,
        "update requisitions set state = 'bogus' where id = {id}"
    )));
    // A blank number.
    assert!(check_violation(raw!(
        id,
        "update requisitions set number = '   ' where id = {id}"
    )));
    assert!(check_violation(raw!(
        id,
        "update requisitions set number = '' where id = {id}"
    )));
    // Cancelled time without the cancelled state, and the state without its time.
    assert!(check_violation(raw!(
        id,
        "update requisitions set cancelled_at = now() where id = {id}"
    )));
    assert!(check_violation(raw!(
        id,
        "update requisitions set state = 'cancelled' where id = {id}"
    )));
    // Ordered time without the ordered state.
    assert!(check_violation(raw!(
        id,
        "update requisitions set approved_at = now(), state = 'approved', ordered_at = now() where id = {id}"
    )));
    // Ordered without an approval time.
    assert!(check_violation(raw!(
        id,
        "update requisitions set state = 'ordered', ordered_at = now() where id = {id}"
    )));
    // A reason of 501 characters.
    assert!(check_violation(raw!(
        id,
        "update requisitions set reason = repeat('x', 501) where id = {id}"
    )));

    // The good rows: approved, then cancelled while keeping its approval time; ordered with both.
    raw!(
        id,
        "update requisitions set state = 'approved', approved_at = now() where id = {id}"
    )?;
    raw!(
        id,
        "update requisitions set state = 'cancelled', approved_at = now(), cancelled_at = now() where id = {id}"
    )?;
    raw!(
        id,
        "update requisitions set state = 'ordered', approved_at = now(), ordered_at = now() where id = {id}"
    )?;
    raw!(id, "update requisitions set reason = repeat('x', 500) where id = {id}")?;

    // The same number twice in a company.
    let duplicate = audit::transaction(async || {
        create!(Requisition {
            company_id: s.alpha.id,
            number: draft.number.clone(),
        })
        .await
    })
    .await;
    assert!(duplicate.is_err_and(|error| db::is_unique_violation(&error)));

    Ok(())
}

#[laravel::test]
async fn every_requisition_line_check_refuses_a_bad_row(_app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    let draft = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1")]).await?;
    let line = first_line(&draft).await?;
    let id = line.id;

    assert!(check_violation(raw!(
        id,
        "update requisition_lines set quantity = 0 where id = {id}"
    )));
    assert!(check_violation(raw!(
        id,
        "update requisition_lines set quantity = -0.001 where id = {id}"
    )));
    assert!(check_violation(raw!(
        id,
        "update requisition_lines set position = -1 where id = {id}"
    )));
    // Above NUMERIC(14,3), and a note over 200 characters: refused by the column itself.
    assert!(
        raw!(
            id,
            "update requisition_lines set quantity = 100000000000 where id = {id}"
        )
        .is_err()
    );
    assert!(
        raw!(
            id,
            "update requisition_lines set note = repeat('x', 201) where id = {id}"
        )
        .is_err()
    );
    // The product's unit category is copied: another one breaks the key.
    assert!(
        raw!(
            id,
            "update requisition_lines set unit_category_id = unit_category_id + 1000 where id = {id}"
        )
        .is_err()
    );
    // A supplier that doesn't exist.
    assert!(
        raw!(
            id,
            "update requisition_lines set supplier_id = 999999999 where id = {id}"
        )
        .is_err_and(|error| db::is_foreign_key_violation(&error))
    );
    raw!(
        id,
        "update requisition_lines set quantity = 99999999999.999, note = repeat('x', 200) where id = {id}"
    )?;

    // A requisition with lines can't be deleted (Cancel only).
    let deleted = audit::transaction(async || draft.clone().delete().await).await;
    assert!(deleted.is_err());
    assert!(Requisition::find(draft.id).await?.is_some());

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Audit log
// ---------------------------------------------------------------------------------------------

fn rows_of(data: Option<&Value>) -> Vec<Value> {
    data.and_then(Value::as_array).cloned().unwrap_or_default()
}

fn fields_of(row: &Value) -> Vec<String> {
    row["changes"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|change| change["field"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

async fn exported(user: &User, company: &Company) -> laravel::Result<Vec<Vec<String>>> {
    let filters: AuditFilters = serde_json::from_value(json!({})).expect("filters");
    let sheet = audit_exports::sheet(company, &filters, Visible::to(user, company).await?).await?;
    Ok(sheet
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| match cell {
                    Cell::Text(text) => text.clone(),
                    _ => String::new(),
                })
                .collect()
        })
        .collect())
}

#[laravel::test]
async fn a_requisitions_entries_stay_in_its_own_company(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let admin = access::ADMINISTRATOR;
    let alpha_reader = member_in(&s.alpha, "Al Reader", "al@edges.test", &[admin, "inventory_user"]).await?;
    let beta_reader = member_in(&s.beta, "Bo Reader", "bo@edges.test", &[admin, "inventory_user"]).await?;
    let root = create!(User::factory() { name: "Su Per", email: "super@edges.test", is_super_admin: true }).await?;
    audit::act_as(&s.alpha_user);
    let alpha_draft = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1").from(&acme)]).await?;

    let requisition_rows = |rows: Vec<Value>| -> usize {
        rows.iter()
            .filter(|row| matches!(row["recordType"].as_str(), Some("requisition" | "requisition_line")))
            .count()
    };

    // Alpha's reader and a super admin (no groups) see both entries in Alpha.
    for user in [&alpha_reader, &root] {
        let response = app.get("/alpha/settings/audit").acting_as(user).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(requisition_rows(rows_of(page.prop("entries.data"))), 2, "{}", user.name);
    }
    // Beta's reader, who may view requisitions in Beta, never sees Alpha's.
    let response = app.get("/beta/settings/audit").acting_as(&beta_reader).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(requisition_rows(rows_of(page.prop("entries.data"))), 0);
    let response = app
        .get("/beta/settings/audit?record_type=requisition")
        .acting_as(&beta_reader)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert!(rows_of(page.prop("entries.data")).is_empty());
    assert!(
        exported(&beta_reader, &s.beta)
            .await?
            .iter()
            .all(|row| row[4] != alpha_draft.number && row[4] != "Hex bolt M8")
    );
    // And the entries carry Alpha only.
    for log in entries("requisition", alpha_draft.id).await? {
        assert_eq!(log.company_id, Some(s.alpha.id));
        assert_eq!(log.owner_company_id, None);
    }

    Ok(())
}

#[laravel::test]
async fn the_audit_log_hides_a_requisition_lines_supplier_without_suppliers_view(
    app: Application,
) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let other = supplier(&s.alpha, "Other Supply").await?;
    let admin = access::ADMINISTRATOR;
    let blind = member_in(&s.alpha, "Bli Nd", "blind@edges.test", &[admin, "inventory_user"]).await?;
    override_access(&s.alpha, &blind, &[(Permission::SuppliersView, false)]).await?;
    let sighted = member_in(
        &s.alpha,
        "Si Ghted",
        "sighted@edges.test",
        &[admin, "inventory_user", "purchase_user"],
    )
    .await?;
    audit::act_as(&s.alpha_user);
    let draft = requisition(
        &s.alpha,
        &s.alpha_user,
        vec![req_line(&bolt, "1").from(&acme).with_note("Shelf B")],
    )
    .await?;
    let mut line = first_line(&draft).await?;
    // A change of the supplier only.
    audit::transaction(async || {
        update!(line {
            supplier_id: Some(other.id)
        })
        .await
    })
    .await?;
    let only_supplier = entries("requisition_line", line.id).await?.pop().expect("an entry");
    assert_eq!(only_supplier.event, "updated");

    let line_rows = async |user: &User| -> Vec<Value> {
        let response = app.get("/alpha/settings/audit").acting_as(user).await;
        let page = response.assert_ok().assert_inertia();
        rows_of(page.prop("entries.data"))
            .into_iter()
            .filter(|row| row["recordType"] == "requisition_line")
            .collect()
    };

    let seen = line_rows(&sighted).await;
    assert_eq!(seen.len(), 2);
    assert!(fields_of(&seen[1]).contains(&"Supplier".to_owned()));
    assert_eq!(fields_of(&seen[0]), ["Supplier"]);

    let hidden = line_rows(&blind).await;
    assert_eq!(hidden.len(), 1, "the supplier-only entry is left out: {hidden:?}");
    assert_eq!(fields_of(&hidden[0]), ["Product", "Quantity", "Note"]);
    let text = serde_json::to_string(&hidden)?;
    assert!(
        !text.contains("Acme Supply") && !text.contains("Other Supply"),
        "{text}"
    );

    // The export reads the same.
    let rows = exported(&blind, &s.alpha).await?;
    let changes: Vec<&String> = rows
        .iter()
        .filter(|row| row[3] == "Requisition line")
        .map(|row| &row[5])
        .collect();
    assert_eq!(changes.len(), 1);
    assert!(
        changes
            .iter()
            .all(|text| !text.contains("Supplier") && !text.contains("Acme"))
    );
    let rows = exported(&sighted, &s.alpha).await?;
    assert_eq!(rows.iter().filter(|row| row[3] == "Requisition line").count(), 2);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Approvals: own, no limit
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn own_means_the_creator_the_requester_or_an_editor(_app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    let manager = async |name: &str, email: &str| -> laravel::Result<User> {
        let user = member_in(&s.alpha, name, email, &["purchase_manager"]).await?;
        override_access(&s.alpha, &user, &[(Permission::RequisitionsApproveOwn, false)]).await?;
        Ok(user)
    };
    let cora = manager("Cora Creator", "cora@edges.test").await?;
    let ed = manager("Ed Editor", "ed@edges.test").await?;
    let rex = manager("Rex Requester", "rex@edges.test").await?;
    let sam = manager("Sam Stranger", "sam@edges.test").await?;
    let olive = member_in(&s.alpha, "Olive Own", "olive@edges.test", &["purchase_manager"]).await?;

    let mut draft = requisition(&s.alpha, &cora, vec![req_line(&bolt, "1")]).await?;
    audit::transaction(async || {
        update!(draft {
            editor_ids: Json(vec![cora.id, ed.id, olive.id]),
        })
        .await
    })
    .await?;
    let zero = Decimal::default();

    for (user, own) in [(&cora, true), (&ed, true), (&rex, true), (&sam, false), (&olive, false)] {
        let reasons = approvals::reasons(user, &s.alpha, &draft, &zero, Some(rex.id)).await?;
        let codes: Vec<&str> = reasons.iter().map(|reason| reason.code.as_str()).collect();
        let expected: &[&str] = if own { &[approvals::OWN_DOCUMENT] } else { &[] };
        assert_eq!(codes, expected, "{}", user.name);
    }
    let eligible: Vec<String> = approvals::eligible_approvers(&s.alpha, &draft, &zero, Some(rex.id))
        .await?
        .into_iter()
        .map(|user| user.name)
        .collect();
    assert!(eligible.contains(&"Sam Stranger".to_owned()));
    assert!(eligible.contains(&"Olive Own".to_owned()));
    for name in ["Cora Creator", "Ed Editor", "Rex Requester"] {
        assert!(!eligible.contains(&name.to_owned()), "{name}: {eligible:?}");
    }

    // The editor's Approve only asks (it's their own); they can't decide the request either, and
    // the stranger can.
    let submitted = approvals::submit::<Requisition>(&ed, &s.alpha, draft.id, Request::default()).await?;
    assert!(
        matches!(submitted, approvals::Submitted::Requested { .. }),
        "{submitted:?}"
    );
    let waiting = Requisition::find_or_fail(draft.id).await?;
    assert_eq!(waiting.state, RequisitionState::ToApprove);
    assert!(
        approvals::approve::<Requisition>(&ed, &s.alpha, draft.id, waiting.approval_id)
            .await
            .is_err()
    );
    assert_eq!(
        Requisition::find_or_fail(draft.id).await?.state,
        RequisitionState::ToApprove
    );
    let approved = approvals::approve::<Requisition>(&sam, &s.alpha, draft.id, waiting.approval_id).await?;
    assert_eq!(approved.state, RequisitionState::Approved);
    assert!(approved.editor_ids.0.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_zero_po_limit_never_stops_a_requisition_approval(_app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    set_approval_limit(&s.alpha, "purchase_manager", Some("0")).await?;
    let pam = member_in(&s.alpha, "Pam Purchase", "pam@edges.test", &["purchase_manager"]).await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@edges.test", &["inventory_user"]).await?;
    let draft = requisition(&s.alpha, &keeper, vec![req_line(&bolt, "99999999999.999")]).await?;

    let huge: Decimal = "999999999999.99".parse().expect("an amount");
    assert!(
        approvals::reasons(&pam, &s.alpha, &draft, &huge, None)
            .await?
            .is_empty()
    );
    approvals::submit::<Requisition>(&keeper, &s.alpha, draft.id, Request::default()).await?;
    let waiting = Requisition::find_or_fail(draft.id).await?;
    let approval = app::models::Approval::find_or_fail(waiting.approval_id.expect("an approval")).await?;
    assert!(
        approval
            .reasons
            .0
            .iter()
            .all(|reason| reason.code != approvals::OVER_LIMIT)
    );
    let approved = approvals::approve::<Requisition>(&pam, &s.alpha, draft.id, Some(approval.id)).await?;
    assert_eq!(approved.state, RequisitionState::Approved);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Records: view and attach per permission, notes and viewers across companies
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn attaching_to_a_requisition_needs_view_and_edit(_app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    let draft = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1")]).await?;
    let target = Target::Requisition(draft.clone());

    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@edges.test", &["inventory_user"]).await?;
    let no_edit = member_in(&s.alpha, "Ned Noedit", "ned@edges.test", &["inventory_user"]).await?;
    override_access(&s.alpha, &no_edit, &[(Permission::RequisitionsEdit, false)]).await?;
    let no_view = member_in(&s.alpha, "Vin Noview", "vin@edges.test", &["inventory_user"]).await?;
    override_access(&s.alpha, &no_view, &[(Permission::RequisitionsView, false)]).await?;
    let root = create!(User::factory() { name: "Su Per", email: "super@edges.test", is_super_admin: true }).await?;
    let both = member_in(&s.alpha, "Bo Th", "both@edges.test", &["inventory_user"]).await?;
    crate::support::join(&s.beta, &both).await?;
    put_in_groups(&s.beta, &both, &["inventory_user"]).await?;

    for (user, view, attach) in [
        (&keeper, true, true),
        (&no_edit, true, false),
        (&no_view, false, false),
        (&root, true, true),
    ] {
        assert_eq!(target.can_view(user, &s.alpha).await?, view, "{} view", user.name);
        assert_eq!(target.can_attach(user, &s.alpha).await?, attach, "{} attach", user.name);
        assert_eq!(
            target.can_attach_fresh(user, &s.alpha).await?,
            attach,
            "{} attach fresh",
            user.name
        );
    }
    // Never from Beta, not even for a super admin or someone with the permissions in both.
    for user in [&root, &both] {
        assert!(!target.can_view(user, &s.beta).await?, "{}", user.name);
        assert!(!target.can_attach(user, &s.beta).await?, "{}", user.name);
        assert_eq!(
            target
                .ensure_can_attach(user, &s.beta)
                .await
                .expect_err("refused")
                .status(),
            404
        );
    }

    Ok(())
}

#[laravel::test]
async fn notes_and_viewers_never_reach_another_companys_requisition(app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@edges.test", &["inventory_user"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_user"]).await?;
    let no_view = member_in(&s.alpha, "Vin Noview", "vin@edges.test", &[access::ADMINISTRATOR]).await?;
    let alpha_draft = requisition(&s.alpha, &keeper, vec![req_line(&bolt, "1")]).await?;
    let beta_draft = requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "1")]).await?;
    let note = |id: i64| json!({ "type": "requisition", "id": id, "body": "Please hurry" });

    // Beta's requisition from Alpha: hidden.
    app.post("/alpha/notes")
        .acting_as(&keeper)
        .json(note(beta_draft.id))
        .await
        .assert_not_found();
    app.get(format!("/alpha/record-viewers?type=requisition&id={}", beta_draft.id))
        .acting_as(&keeper)
        .await
        .assert_not_found();
    let response = app
        .post("/beta/notes")
        .acting_as(&keeper)
        .json(note(beta_draft.id))
        .await;
    let status = response.status().as_u16();
    assert!(status == 403 || status == 404, "got {status}");

    // Alpha's own: with requisitions:view, not without.
    app.post("/alpha/notes")
        .acting_as(&no_view)
        .json(note(alpha_draft.id))
        .await
        .assert_forbidden();
    app.get(format!("/alpha/record-viewers?type=requisition&id={}", alpha_draft.id))
        .acting_as(&no_view)
        .await
        .assert_forbidden();
    app.post("/alpha/notes")
        .acting_as(&keeper)
        .json(note(alpha_draft.id))
        .await
        .assert_redirect();
    let response = app
        .get(format!("/alpha/record-viewers?type=requisition&id={}", alpha_draft.id))
        .acting_as(&keeper)
        .await;
    response.assert_ok();
    let names: Vec<String> = response
        .json()
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|user| user["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    assert!(names.contains(&"Kim Keeper".to_owned()));
    assert!(!names.contains(&"Vin Noview".to_owned()));
    assert!(!names.contains(&"Bea Member".to_owned()));

    Ok(())
}

#[laravel::test]
async fn a_requisition_notification_is_redacted_without_requisitions_view(_app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@edges.test", &["inventory_user"]).await?;
    let lost = member_in(&s.alpha, "Los T", "lost@edges.test", &["inventory_user"]).await?;
    override_access(&s.alpha, &lost, &[(Permission::RequisitionsView, false)]).await?;
    let alpha_draft = requisition(&s.alpha, &keeper, vec![req_line(&bolt, "1")]).await?;
    let beta_draft = requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "1")]).await?;
    let send = async |recipient: &User, requisition: &Requisition| {
        notifications::send(
            Some(&s.alpha_user),
            recipient.id,
            &s.alpha,
            NotificationKind::ApprovalRequested,
            &Target::Requisition(requisition.clone()),
            NotificationData {
                number: Some(requisition.number.clone()),
                ..Default::default()
            },
        )
        .await
    };

    let own = send(&keeper, &alpha_draft).await?;
    // Both companies number it REQ2600001: the Beta one must still read as nothing.
    let crossed = send(&keeper, &beta_draft).await?;
    let hidden = send(&lost, &alpha_draft).await?;

    let lines = notifications::lines(&keeper, vec![own, crossed]).await?;
    let own = serde_json::to_value(&lines[0])?;
    assert_eq!(own["label"], Value::String(alpha_draft.number.clone()));
    assert_eq!(own["data"]["number"], Value::String(alpha_draft.number.clone()));
    assert!(own["data"].get("amount").is_none(), "{own}");
    let crossed = serde_json::to_value(&lines[1])?;
    assert_eq!(crossed["label"], Value::Null, "{crossed}");
    assert_eq!(crossed["data"], json!({}), "{crossed}");

    let lines = notifications::lines(&lost, vec![hidden]).await?;
    let hidden = serde_json::to_value(&lines[0])?;
    assert_eq!(hidden["label"], Value::Null, "{hidden}");
    assert_eq!(hidden["data"], json!({}), "{hidden}");
    assert_eq!(hidden["recordType"], "requisition");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Inventory: User grant migration
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_grant_skips_groups_that_already_ask_for_stock(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Alpha's Inventory: User lost them; Beta's still has them all (from its defaults).
    let alpha_users = group(&s.alpha, "inventory_user").await?;
    let beta_users = group(&s.beta, "inventory_user").await?;
    let alpha_id = alpha_users.id;
    db::query!("delete from group_permissions where permission like 'requisitions:%' and group_id = {alpha_id}")
        .statement()
        .await?;
    let permissions = async |group_id: i64| -> laravel::Result<Vec<String>> {
        let mut held: Vec<String> = GroupPermission::query()
            .filter(GroupPermission::group_id.eq(group_id))
            .get()
            .await?
            .into_iter()
            .map(|row| row.permission)
            .collect();
        held.sort();
        Ok(held)
    };
    let beta_before = permissions(beta_users.id).await?;
    let beta_entries = entries("group", beta_users.id).await?.len();
    let alpha_entries = entries("group", alpha_users.id).await?.len();
    let total = AuditLog::query().count().await?;

    for _ in 0..2 {
        let mut tx = db::begin().await?;
        access::grant_requisitions_to_inventory_users(&mut tx).await?;
        tx.commit().await?;
    }

    assert_eq!(AuditLog::query().count().await?, total + 1);
    assert_eq!(entries("group", alpha_users.id).await?.len(), alpha_entries + 1);
    assert_eq!(entries("group", beta_users.id).await?.len(), beta_entries);
    assert_eq!(permissions(beta_users.id).await?, beta_before);
    let alpha_after = permissions(alpha_users.id).await?;
    for permission in ["requisitions:create", "requisitions:edit", "requisitions:view"] {
        assert!(alpha_after.contains(&permission.to_owned()), "{permission}");
    }
    // Nothing more than the three.
    assert!(!alpha_after.contains(&"requisitions:approve".to_owned()));
    // No duplicate rows.
    let mut deduped = alpha_after.clone();
    deduped.dedup();
    assert_eq!(deduped, alpha_after);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Units
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_unit_stops_being_in_use_when_its_only_requisition_line_moves_off_it(
    app: Application,
) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let admin = crate::support::manager_of(&s.alpha, "Ada Admin", "ada@edges.test").await?;
    let in_use = async |unit: &Unit| -> bool {
        let response = app.get(format!("/alpha/units/{}", unit.id)).acting_as(&admin).await;
        let page = response.assert_ok().assert_inertia();
        page.prop("inUse").and_then(Value::as_bool).expect("inUse")
    };

    // A cancelled requisition's line still counts.
    let mut cancelled = requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "2").in_unit(box_of_100.id)]).await?;
    audit::transaction(async || {
        update!(cancelled {
            state: RequisitionState::Cancelled,
            cancelled_at: Some(laravel::now().timestamp()),
        })
        .await
    })
    .await?;
    assert!(in_use(&box_of_100).await);

    let mut line = first_line(&cancelled).await?;
    audit::transaction(async || update!(line { unit_id: Unit::PCS }).await).await?;
    assert!(!in_use(&box_of_100).await);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Attachments on a requisition's notes
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn files_attach_to_a_requisition_only_with_requisitions_edit_in_its_company(
    app: Application,
) -> laravel::Result<()> {
    let _disk = laravel::storage::fake("local")?;
    let Setup { s, bolt, .. } = setup().await?;
    // Inventory: User edits no products, contacts or POs: requisitions:edit alone lets them attach.
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@edges.test", &["inventory_user"]).await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@edges.test", &["viewer"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_user"]).await?;
    let alpha_draft = requisition(&s.alpha, &keeper, vec![req_line(&bolt, "1")]).await?;
    let beta_draft = requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "1")]).await?;
    let upload = async |user: &User, url: &str, id: i64| {
        app.post(url)
            .acting_as(user)
            .header("accept", "application/json")
            .form([
                ("record_type", "requisition".to_owned()),
                ("record_id", id.to_string()),
                ("body", "Quote attached".to_owned()),
            ])
            .attach(
                "files[]",
                laravel::http::client::Attachment::from_data(crate::support::pdf(), "quote.pdf"),
            )
            .await
    };
    let attached = async |requisition: &Requisition| -> laravel::Result<u64> {
        app::models::Attachment::query()
            .filter(app::models::Attachment::record_id.eq(requisition.id))
            .count()
            .await
    };

    upload(&viewer, "/alpha/attachments", alpha_draft.id)
        .await
        .assert_forbidden();
    upload(&keeper, "/alpha/attachments", beta_draft.id)
        .await
        .assert_not_found();
    let response = upload(&keeper, "/beta/attachments", beta_draft.id).await;
    let status = response.status().as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    assert_eq!(attached(&beta_draft).await?, 0);
    assert_eq!(attached(&alpha_draft).await?, 0);

    upload(&keeper, "/alpha/attachments", alpha_draft.id)
        .await
        .assert_redirect();
    assert_eq!(attached(&alpha_draft).await?, 1);

    Ok(())
}
