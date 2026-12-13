//! Sprint 17 slice A1, requisitions core: numbers per company, the schema's keys and checks, the
//! records registry, history and its Audit log visibility, used by and in use, Inventory: User's
//! new default access and its migration, approvals without an amount or a limit, and the routes
//! answering 404 until their slices land.

use crate::support::{
    TwoCompanies, approved_requisition, assert_cannot_reach, contact_manager_of, entries, group, manager_of, member_in,
    override_access, po_line, po_lines, product, purchase_order, put_in_groups, req_line, requisition,
    set_approval_limit, supplier, two_companies,
};
use app::access::{self, Permission};
use app::approvals::{self, Approvable, Request, Stage, Submitted};
use app::audit;
use app::models::{
    Approval, ApprovalState, AuditLog, Company, GroupPermission, Partner, Product, PurchaseOrder, PurchaseOrderLine,
    Requisition, RequisitionLine, RequisitionState, Unit, User,
};
use app::numbering;
use app::records::{self, RecordType, Target};
use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

fn at(time: &str) -> Timestamp {
    time.parse().expect("a timestamp")
}

fn check_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_check_violation(&error))
}

fn key_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_foreign_key_violation(&error))
}

/// Two companies, Acme Supply (a supplier owned by Alpha), a Hex bolt M8 counted in pcs and a
/// "Box of 100" unit.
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

async fn reload(requisition: &Requisition) -> Requisition {
    Requisition::find_or_fail(requisition.id)
        .await
        .expect("the requisition")
}

async fn lines_of(requisition: &Requisition) -> laravel::Result<Vec<RequisitionLine>> {
    RequisitionLine::query()
        .filter(RequisitionLine::requisition_id.eq(requisition.id))
        .order_by(RequisitionLine::position)
        .get()
        .await
}

async fn holds(user: &User, company: &Company, permission: Permission) -> laravel::Result<bool> {
    Ok(access::fresh_grants(company.id, user.id).await?.allows(permission))
}

// ---------------------------------------------------------------------------------------------
// Numbers
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn requisition_numbers_count_per_company(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let Setup { s, bolt, .. } = setup().await?;
    let alpha_first = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "5")]).await?;
    let beta_first = requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "1")]).await?;
    let alpha_second = requisition(&s.alpha, &s.alpha_user, vec![]).await?;

    assert_eq!(alpha_first.number, "REQ2600001");
    assert_eq!(beta_first.number, "REQ2600001");
    assert_eq!(alpha_second.number, "REQ2600002");
    let saved = reload(&alpha_first).await;
    assert_eq!(saved.state, RequisitionState::Draft);
    assert_eq!(saved.editor_ids.0, [s.alpha_user.id]);
    assert_eq!(saved.approval_id, None);
    // Requisitions take their own counter: the PO counter is untouched.
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO2600001");

    Ok(())
}

#[laravel::test]
async fn a_taken_requisition_number_becomes_the_number_fields_error(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let Setup { s, .. } = setup().await?;
    let raw = async |company: &Company, number: &str| {
        audit::transaction(async || {
            create!(Requisition {
                company_id: company.id,
                number: number,
            })
            .await
        })
        .await
    };
    raw(&s.alpha, "REQ2600001").await?;

    let saved = audit::transaction(async || {
        let number = numbering::next(&s.alpha, Requisition::NUMBER_CODE).await?;
        create!(Requisition {
            company_id: s.alpha.id,
            number: number,
        })
        .await
    })
    .await;
    let error = numbering::explain_taken_document_number(saved, "REQ2600001", Requisition::NOUN)
        .await
        .expect_err("refused");
    let invalid = error.downcast_ref::<InvalidInput>().expect("a validation error");
    assert_eq!(
        invalid
            .errors()
            .first()
            .map(|(field, messages)| (field.as_str(), messages[0].as_str())),
        Some((
            "number",
            "REQ2600001 was just taken by another requisition. Save again."
        ))
    );

    // The same number in another company is fine.
    raw(&s.beta, "REQ2600001").await?;

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Schema
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_database_refuses_bad_requisitions_and_lines(_app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    let draft = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1")]).await?;

    let line = async |quantity: &str, unit_id: i64, position: i32| {
        audit::transaction(async || {
            create!(RequisitionLine {
                company_id: s.alpha.id,
                requisition_id: draft.id,
                position: position,
                product_id: bolt.id,
                unit_category_id: bolt.unit_category_id,
                quantity: quantity.parse::<Decimal>().expect("a quantity"),
                unit_id: unit_id,
            })
            .await
        })
        .await
    };
    assert!(check_violation(line("0", Unit::PCS, 1).await));
    assert!(check_violation(line("-1", Unit::PCS, 1).await));
    assert!(check_violation(line("1", Unit::PCS, -1).await));
    // A unit of another category than the product's.
    assert!(key_violation(line("1", Unit::KG, 1).await));
    line("0.001", Unit::PCS, 1).await?;

    // Cancelled needs its time, approved and ordered their approval time, ordered its order time.
    let state = async |state: RequisitionState| {
        let mut draft = draft.clone();
        audit::transaction(async || update!(draft { state: state }).await).await
    };
    assert!(check_violation(state(RequisitionState::Cancelled).await));
    assert!(check_violation(state(RequisitionState::Approved).await));
    assert!(check_violation(state(RequisitionState::Ordered).await));
    state(RequisitionState::ToApprove).await?;

    // A reason up to 500 characters.
    let reason = async |text: String| {
        let mut draft = draft.clone();
        audit::transaction(async || {
            update!(draft {
                reason: Some(text.clone())
            })
            .await
        })
        .await
    };
    assert!(check_violation(reason("é".repeat(501)).await));
    reason("é".repeat(500)).await?;

    Ok(())
}

#[laravel::test]
async fn composite_keys_keep_every_link_inside_its_company(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let alpha_requisition = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1")]).await?;
    let beta_requisition = requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "1")]).await?;

    // A line in Beta can't belong to Alpha's requisition.
    let line_in = async |company: &Company, requisition: &Requisition| {
        audit::transaction(async || {
            create!(RequisitionLine {
                company_id: company.id,
                requisition_id: requisition.id,
                position: 1,
                product_id: bolt.id,
                unit_category_id: bolt.unit_category_id,
                quantity: Decimal::from(1),
                unit_id: Unit::PCS,
            })
            .await
        })
        .await
    };
    assert!(key_violation(line_in(&s.beta, &alpha_requisition).await));
    line_in(&s.beta, &beta_requisition).await?;

    // A line links only to a PO line of its own company.
    let beta_order = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "2")]).await?;
    let alpha_order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    let beta_po_line = po_lines(&beta_order).await?.remove(0);
    let alpha_po_line = po_lines(&alpha_order).await?.remove(0);
    let link = async |po_line: &PurchaseOrderLine| {
        let mut line = lines_of(&alpha_requisition).await?.remove(0);
        audit::transaction(async || {
            update!(line {
                purchase_order_line_id: Some(po_line.id)
            })
            .await
        })
        .await
    };
    assert!(key_violation(link(&beta_po_line).await));
    link(&alpha_po_line).await?;

    // A PO links only to a requisition of its own company.
    let point_po = async |requisition: &Requisition| {
        let mut order = alpha_order.clone();
        audit::transaction(async || {
            update!(order {
                requisition_id: Some(requisition.id)
            })
            .await
        })
        .await
    };
    assert!(key_violation(point_po(&beta_requisition).await));
    point_po(&alpha_requisition).await?;
    assert_eq!(
        PurchaseOrder::find_or_fail(alpha_order.id).await?.requisition_id,
        Some(alpha_requisition.id)
    );

    // A requisition's approval is one of its own company.
    let approval_in = async |company: &Company, record_id: i64| {
        create!(Approval {
            company_id: company.id,
            record_type: RecordType::Requisition,
            record_id: record_id,
            reasons: Json(Vec::new()),
            amount: Decimal::default(),
            requested_by: Some(s.alpha_user.id),
            requested_at: laravel::now().timestamp(),
        })
        .await
    };
    let beta_approval = approval_in(&s.beta, beta_requisition.id).await?;
    let alpha_approval = approval_in(&s.alpha, alpha_requisition.id).await?;
    let point = async |approval_id: i64| {
        let mut requisition = alpha_requisition.clone();
        audit::transaction(async || {
            update!(requisition {
                approval_id: Some(approval_id)
            })
            .await
        })
        .await
    };
    assert!(key_violation(point(beta_approval.id).await));
    point(alpha_approval.id).await?;

    Ok(())
}

#[laravel::test]
async fn deleting_a_po_line_only_unlinks_its_requisition_line(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let ordered = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1").from(&acme)]).await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    let first_po_line = po_lines(&order).await?.remove(0);
    let mut line = lines_of(&ordered).await?.remove(0);
    audit::transaction(async || {
        update!(line {
            purchase_order_line_id: Some(first_po_line.id)
        })
        .await
    })
    .await?;

    // A buyer removes the line from the draft PO: the requisition keeps its line, unlinked.
    audit::transaction(async || first_po_line.clone().delete().await).await?;

    let kept = RequisitionLine::find_or_fail(line.id).await?;
    assert_eq!(kept.purchase_order_line_id, None);
    assert_eq!(kept.company_id, s.alpha.id);

    // And a PO line comes from one requisition line at most.
    let second_po_line = {
        let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
        po_lines(&order).await?.remove(0)
    };
    let other = requisition(
        &s.alpha,
        &s.alpha_user,
        vec![req_line(&bolt, "1"), req_line(&bolt, "2")],
    )
    .await?;
    let mut two = lines_of(&other).await?;
    let (mut first, mut second) = (two.remove(0), two.remove(0));
    audit::transaction(async || {
        update!(first {
            purchase_order_line_id: Some(second_po_line.id)
        })
        .await
    })
    .await?;
    let again = audit::transaction(async || {
        update!(second {
            purchase_order_line_id: Some(second_po_line.id)
        })
        .await
    })
    .await;
    assert!(again.is_err_and(|error| db::is_unique_violation(&error)));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Records registry
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_requisition_is_a_record_only_in_its_company(_app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    let draft = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1")]).await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@requisitions.test", &["inventory_user"]).await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@requisitions.test", &["viewer"]).await?;
    let admin = member_in(&s.alpha, "Ada Admin", "ada@requisitions.test", &[access::ADMINISTRATOR]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["purchase_manager"]).await?;

    let target = Target::find_or_404("requisition", draft.id).await?;
    assert_eq!(target.label(), draft.number);
    assert_eq!(target.record_type(), RecordType::Requisition);
    assert_eq!(target.company_id(), Some(s.alpha.id));
    assert_eq!(target.url(&s.alpha), format!("/alpha/requisitions/{}", draft.id));
    assert_eq!(RecordType::from_key("requisition"), Some(RecordType::Requisition));
    assert_eq!(RecordType::Requisition.key(), "requisition");
    assert_eq!(RecordType::Requisition.noun(), "requisition");
    assert_eq!(draft.target().id(), draft.id);

    // View with `requisitions:view`; attach with `requisitions:edit` too.
    assert!(target.can_view(&keeper, &s.alpha).await?);
    assert!(target.can_attach(&keeper, &s.alpha).await?);
    assert!(target.can_view(&viewer, &s.alpha).await?);
    assert!(
        !target.can_attach(&viewer, &s.alpha).await?,
        "Viewer has no requisitions:edit"
    );
    assert!(
        !target.can_view(&admin, &s.alpha).await?,
        "Administrator has no requisitions:view"
    );
    assert!(!target.can_attach(&admin, &s.alpha).await?);
    assert!(target.can_view_fresh(&keeper, &s.alpha).await?);
    assert!(target.can_attach_fresh(&keeper, &s.alpha).await?);

    // Never from another company, and its existence stays hidden there (404, not 403).
    assert!(!target.can_view(&s.beta_user, &s.beta).await?);
    assert!(!target.can_attach(&s.beta_user, &s.beta).await?);
    assert!(!target.can_view_fresh(&s.beta_user, &s.beta).await?);
    let refused = target
        .ensure_can_view(&s.beta_user, &s.beta)
        .await
        .expect_err("refused");
    assert_eq!(refused.status(), 404);
    let refused = target
        .ensure_can_attach(&s.beta_user, &s.beta)
        .await
        .expect_err("refused");
    assert_eq!(refused.status(), 404);
    let refused = target.ensure_can_view(&admin, &s.alpha).await.expect_err("refused");
    assert_eq!(refused.status(), 403);
    assert!(records::viewers(&s.beta, &target).await?.is_empty());

    // Who the pickers offer: members with `requisitions:view` only.
    let names: Vec<String> = records::viewers(&s.alpha, &target)
        .await?
        .into_iter()
        .map(|user| user.name)
        .collect();
    assert!(names.contains(&"Kim Keeper".to_owned()));
    assert!(names.contains(&"Vic Viewer".to_owned()));
    assert!(!names.contains(&"Ada Admin".to_owned()));

    // An unknown id is a 404.
    assert!(Target::find_or_404("requisition", draft.id + 1000).await.is_err());

    Ok(())
}

#[laravel::test]
async fn stub_requisition_routes_answer_404_until_their_slices_land(app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["purchase_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["purchase_manager"]).await?;
    let alpha_draft = requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1")]).await?;
    let beta_draft = requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "1")]).await?;

    // The requisition page, Cancel and Back to draft landed with slice A2; the list, its export,
    // the approval steps and Create purchase orders are still stubs.
    for url in ["/alpha/requisitions", "/alpha/requisitions/export"] {
        app.get(url).acting_as(&s.alpha_user).await.assert_not_found();
    }
    for (method, path) in [
        ("POST", "/{id}/orders"),
        ("POST", "/{id}/approval"),
        ("PUT", "/{id}/approval"),
        ("DELETE", "/{id}/approval"),
    ] {
        let url = format!(
            "/alpha/requisitions{}",
            path.replace("{id}", &alpha_draft.id.to_string())
        );
        let request = match method {
            "POST" => app.post(&url),
            "PUT" => app.put(&url),
            _ => app.delete(&url),
        };
        request
            .acting_as(&s.alpha_user)
            .json(json!({}))
            .await
            .assert_not_found();
    }

    // Another company's requisition, and another company's URL, never load.
    assert_cannot_reach(&app, &s.alpha_user, &format!("/alpha/requisitions/{}", beta_draft.id)).await;
    assert_cannot_reach(&app, &s.alpha_user, &format!("/beta/requisitions/{}", beta_draft.id)).await;
    assert_cannot_reach(&app, &s.alpha_user, "/beta/requisitions").await;

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

fn changes_of(log: &AuditLog) -> Vec<(String, Option<String>, Option<String>)> {
    log.changes
        .0
        .iter()
        .map(|change| (change.field.clone(), change.old.clone(), change.new.clone()))
        .collect()
}

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> (String, Option<String>, Option<String>) {
    (field.to_owned(), old.map(str::to_owned), new.map(str::to_owned))
}

#[laravel::test]
async fn a_requisition_and_its_lines_write_their_history(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    audit::act_as(&s.alpha_user);
    let draft = requisition(
        &s.alpha,
        &s.alpha_user,
        vec![
            req_line(&bolt, "5")
                .in_unit(box_of_100.id)
                .from(&acme)
                .with_note("For the north shelf"),
        ],
    )
    .await?;

    // The line shows in the requisition's History, named after its product.
    let line = lines_of(&draft).await?.remove(0);
    let line_log = entries("requisition_line", line.id).await?.remove(0);
    assert_eq!(line_log.event, "created");
    assert_eq!(line_log.record_label, "Hex bolt M8");
    assert_eq!(
        (line_log.subject_type.as_str(), line_log.subject_id),
        ("requisition", draft.id)
    );
    assert_eq!(line_log.company_id, Some(s.alpha.id));
    assert_eq!(
        changes_of(&line_log),
        [
            change("Product", None, Some("Hex bolt M8")),
            change("Quantity", None, Some("5 Box of 100")),
            change("Supplier", None, Some("Acme Supply")),
            change("Note", None, Some("For the north shelf")),
        ]
    );
    let created = entries("requisition", draft.id).await?;
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].event, "created");
    assert_eq!(created[0].record_label, draft.number);
    assert_eq!(created[0].user_name, s.alpha_user.name);

    // A unit change reads as the quantity's.
    let mut line = line;
    audit::transaction(async || update!(line { unit_id: Unit::PCS }).await).await?;
    let log = entries("requisition_line", line.id).await?.pop().expect("an entry");
    assert_eq!(log.event, "updated");
    assert_eq!(
        changes_of(&log),
        [change("Quantity", Some("5 Box of 100"), Some("5 pcs"))]
    );

    // Each step names itself; the fields read as labels.
    let mut req = reload(&draft).await;
    let now = laravel::now().timestamp();
    let step = async |req: &mut Requisition, state: RequisitionState| -> laravel::Result<String> {
        audit::transaction(async || {
            update!(req {
                state: state,
                approved_at: Some(now),
                ordered_at: (state == RequisitionState::Ordered).then_some(now),
            })
            .await
        })
        .await?;
        Ok(entries("requisition", req.id).await?.pop().expect("an entry").event)
    };
    assert_eq!(
        step(&mut req, RequisitionState::ToApprove).await?,
        "requisition.approval_requested"
    );
    assert_eq!(
        step(&mut req, RequisitionState::Approved).await?,
        "requisition.approved"
    );
    assert_eq!(step(&mut req, RequisitionState::Ordered).await?, "requisition.ordered");
    let log = entries("requisition", req.id).await?.pop().expect("an entry");
    assert_eq!(changes_of(&log), [change("State", Some("Approved"), Some("Ordered"))]);

    let mut other = requisition(&s.alpha, &s.alpha_user, vec![]).await?;
    audit::transaction(async || {
        update!(other {
            state: RequisitionState::Cancelled,
            cancelled_at: Some(now),
            cancel_reason: Some("Not needed".to_owned()),
        })
        .await
    })
    .await?;
    let log = entries("requisition", other.id).await?.pop().expect("an entry");
    assert_eq!(log.event, "requisition.cancelled");
    assert_eq!(
        changes_of(&log),
        [
            change("State", Some("Draft"), Some("Cancelled")),
            change("Cancellation reason", None, Some("Not needed")),
        ]
    );

    let mut reasoned = requisition(&s.alpha, &s.alpha_user, vec![]).await?;
    let needed: laravel::time::civil::Date = "2026-12-24".parse().expect("a date");
    audit::transaction(async || {
        update!(reasoned {
            needed_by: Some(needed),
            reason: Some("Year-end count".to_owned()),
        })
        .await
    })
    .await?;
    let log = entries("requisition", reasoned.id).await?.pop().expect("an entry");
    assert_eq!(log.event, "updated");
    assert_eq!(
        changes_of(&log),
        [
            change("Needed by", None, Some("2026-12-24")),
            change("Purpose", None, Some("Year-end count")),
        ]
    );

    Ok(())
}

#[test]
fn requisition_events_and_record_types_have_labels() {
    for (event, label) in [
        ("requisition.approval_requested", "Approval requested"),
        ("requisition.approved", "Approved"),
        ("requisition.refused", "Refused"),
        ("requisition.approval_withdrawn", "Approval request withdrawn"),
        ("requisition.reset_to_draft", "Back to draft"),
        ("requisition.cancelled", "Cancelled"),
        ("requisition.ordered", "Ordered"),
    ] {
        assert!(audit::EVENTS.contains(&event), "{event} is filterable");
        assert_eq!(audit::event_label(event), label);
    }
    for (record_type, label) in [("requisition", "Requisition"), ("requisition_line", "Requisition line")] {
        assert!(audit::RECORD_TYPES.contains(&record_type));
        assert_eq!(audit::record_type_label(record_type), label);
    }
    // A requisition belongs to one company: never shared.
    assert!(!audit::SHARED_RECORD_TYPES.contains(&"requisition"));
    assert_eq!(Requisition::RULES.events.requested, "requisition.approval_requested");
    assert_eq!(Requisition::RULES.events.withdrawn, "requisition.approval_withdrawn");
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

#[laravel::test]
async fn the_audit_log_shows_requisitions_only_with_requisitions_view(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let admin = access::ADMINISTRATOR;
    let without = member_in(&s.alpha, "Nora Noreq", "nora@requisitions.test", &[admin]).await?;
    let with = member_in(
        &s.alpha,
        "Wes Withreq",
        "wes@requisitions.test",
        &[admin, "inventory_user"],
    )
    .await?;
    let denied = member_in(
        &s.alpha,
        "Dee Denied",
        "dee@requisitions.test",
        &[admin, "inventory_user"],
    )
    .await?;
    override_access(&s.alpha, &denied, &[(Permission::RequisitionsView, false)]).await?;
    // An actor whose only entries in Alpha's log are on requisitions.
    let rae = create!(User::factory() { name: "Rae Requests", email: "rae@requisitions.test" }).await?;
    audit::act_as(&rae);
    requisition(&s.alpha, &rae, vec![req_line(&bolt, "1").from(&acme)]).await?;

    let types = ["requisition".to_owned(), "requisition_line".to_owned()];
    for (user, sees) in [(&without, false), (&denied, false), (&with, true)] {
        let response = app.get("/alpha/settings/audit").acting_as(user).await;
        let page = response.assert_ok().assert_inertia();
        let rows = page
            .prop("entries.data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let kinds: Vec<String> = rows
            .iter()
            .filter_map(|row| row["recordType"].as_str().map(str::to_owned))
            .collect();
        let who = &user.name;
        for kind in &types {
            assert_eq!(kinds.contains(kind), sees, "{who}: rows {kind}");
            assert_eq!(
                strings(page.prop("recordTypes")).contains(kind),
                sees,
                "{who}: filter {kind}"
            );
        }
        assert_eq!(
            strings(page.prop("events"))
                .iter()
                .any(|event| event.starts_with("requisition.")),
            sees,
            "{who}: events"
        );
        let actors: Vec<String> = page
            .prop("users")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|option| option["label"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(actors.contains(&"Rae Requests".to_owned()), sees, "{who}: actors");
    }

    // Asking for them by filter gets nothing either.
    for url in [
        "/alpha/settings/audit?record_type=requisition_line".to_owned(),
        format!("/alpha/settings/audit?user={}", rae.id),
    ] {
        let response = app.get(&url).acting_as(&without).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(
            page.prop("entries.data").and_then(Value::as_array).map(Vec::len),
            Some(0),
            "{url}"
        );
    }

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Used by and in use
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
async fn a_requisition_line_makes_its_product_and_supplier_used_by_its_company(
    app: Application,
) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let other = supplier(&s.alpha, "Other Supply").await?;
    let manager = contact_manager_of(&s.alpha, "Cam Contacts", "cam@requisitions.test").await?;
    put_in_groups(&s.alpha, &manager, &["inventory_user"]).await?;
    let used_by = async |url: String, path: &str| -> Vec<String> {
        let response = app.get(url).acting_as(&manager).await;
        let page = response.assert_ok().assert_inertia();
        names(page.prop(path))
    };
    assert!(
        used_by(format!("/alpha/products/{}", bolt.id), "product.usedBy")
            .await
            .is_empty()
    );

    // Beta asks for the bolt from Acme; a line without a supplier names no contact.
    requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "1").from(&acme)]).await?;
    requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "1")]).await?;
    // Alpha's own requisitions never list Alpha.
    requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "1").from(&other)]).await?;

    assert_eq!(
        used_by(format!("/alpha/products/{}", bolt.id), "product.usedBy").await,
        ["Beta"]
    );
    assert_eq!(
        used_by(format!("/alpha/contacts/{}", acme.id), "partner.usedBy").await,
        ["Beta"]
    );
    assert!(
        used_by(format!("/alpha/contacts/{}", other.id), "partner.usedBy")
            .await
            .is_empty()
    );

    Ok(())
}

#[laravel::test]
async fn a_unit_used_only_by_a_requisition_line_is_in_use(app: Application) -> laravel::Result<()> {
    let Setup {
        s, bolt, box_of_100, ..
    } = setup().await?;
    let admin = manager_of(&s.alpha, "Ada Admin", "ada@requisitions.test").await?;
    let in_use = async |unit: &Unit| -> bool {
        let response = app.get(format!("/alpha/units/{}", unit.id)).acting_as(&admin).await;
        let page = response.assert_ok().assert_inertia();
        page.prop("inUse").and_then(Value::as_bool).expect("inUse")
    };
    assert!(!in_use(&box_of_100).await);

    requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "2").in_unit(box_of_100.id)]).await?;

    assert!(in_use(&box_of_100).await);
    app.delete(format!("/alpha/units/{}", box_of_100.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_invalid(&["unit"]);
    app.put(format!("/alpha/units/{}", box_of_100.id))
        .acting_as(&admin)
        .json(json!({
            "name": "Box of 100",
            "unit_category_id": box_of_100.unit_category_id,
            "factor": "50",
        }))
        .await
        .assert_invalid(&["factor"]);
    assert!(Unit::find(box_of_100.id).await?.is_some());

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Inventory: User's access
// ---------------------------------------------------------------------------------------------

async fn inventory_user_requisition_permissions(company: &Company) -> laravel::Result<Vec<String>> {
    let group = group(company, "inventory_user").await?;
    let mut permissions: Vec<String> = GroupPermission::query()
        .filter(GroupPermission::group_id.eq(group.id))
        .get()
        .await?
        .into_iter()
        .map(|row| row.permission)
        .filter(|permission| permission.starts_with("requisitions:"))
        .collect();
    permissions.sort();
    Ok(permissions)
}

const ASKS_FOR_STOCK: [&str; 3] = ["requisitions:create", "requisitions:edit", "requisitions:view"];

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
async fn a_new_companys_inventory_user_asks_for_stock(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@requisitions.test", &["inventory_user"]).await?;

    assert_eq!(inventory_user_requisition_permissions(&s.alpha).await?, ASKS_FOR_STOCK);
    for permission in [
        Permission::RequisitionsView,
        Permission::RequisitionsCreate,
        Permission::RequisitionsEdit,
    ] {
        assert!(holds(&keeper, &s.alpha, permission).await?, "{permission:?}");
        // Not in another company.
        assert!(!holds(&keeper, &s.beta, permission).await?, "{permission:?} in Beta");
    }
    for permission in [
        Permission::RequisitionsApprove,
        Permission::RequisitionsApproveOwn,
        Permission::RequisitionsReject,
        Permission::RequisitionsFulfill,
        Permission::RequisitionsCancel,
        Permission::SuppliersView,
    ] {
        assert!(!holds(&keeper, &s.alpha, permission).await?, "{permission:?}");
    }
    // Inventory: Manager gets them through Inventory: User.
    let manager = member_in(&s.alpha, "Max Manager", "max@requisitions.test", &["inventory_manager"]).await?;
    assert!(holds(&manager, &s.alpha, Permission::RequisitionsCreate).await?);

    Ok(())
}

#[laravel::test]
async fn the_migration_gives_existing_inventory_users_requisitions(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Existing companies, as before the migration: Inventory: User without them, except Beta's,
    // which an admin already gave `requisitions:view`.
    db::query!(
        "delete from group_permissions where permission like 'requisitions:%' \
         and group_id in (select id from groups where key = 'inventory_user')"
    )
    .statement()
    .await?;
    let beta_users = group(&s.beta, "inventory_user").await?;
    let beta_group_id = beta_users.id;
    db::query!("insert into group_permissions (group_id, permission) values ({beta_group_id}, 'requisitions:view')")
        .insert()
        .await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@requisitions.test", &["inventory_user"]).await?;
    assert!(!holds(&keeper, &s.alpha, Permission::RequisitionsCreate).await?);
    let purchase_user = group(&s.alpha, "purchase_user").await?;
    let purchase_user_before = permission_labels(purchase_user.id).await?;
    let alpha_users = group(&s.alpha, "inventory_user").await?;
    let alpha_before = permission_labels(alpha_users.id).await?;
    let beta_before = permission_labels(beta_users.id).await?;
    let history_before = AuditLog::query().count().await?;

    let mut tx = db::begin().await?;
    access::grant_requisitions_to_inventory_users(&mut tx).await?;
    tx.commit().await?;

    for company in [&s.alpha, &s.beta] {
        assert_eq!(inventory_user_requisition_permissions(company).await?, ASKS_FOR_STOCK);
    }
    assert!(holds(&keeper, &s.alpha, Permission::RequisitionsView).await?);
    assert!(holds(&keeper, &s.alpha, Permission::RequisitionsCreate).await?);
    assert!(holds(&keeper, &s.alpha, Permission::RequisitionsEdit).await?);
    // Other groups are untouched.
    assert_eq!(permission_labels(purchase_user.id).await?, purchase_user_before);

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
                .is_some_and(|text| text.contains("Create requisitions"))
        );
        assert_eq!(changes_of(&log), [("Permissions".to_owned(), before, after)]);
    }

    // Running it again changes and logs nothing.
    let mut tx = db::begin().await?;
    access::grant_requisitions_to_inventory_users(&mut tx).await?;
    tx.commit().await?;
    assert_eq!(inventory_user_requisition_permissions(&s.alpha).await?, ASKS_FOR_STOCK);
    assert_eq!(AuditLog::query().count().await?, history_before + 2);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Approvals: no amount, no limit
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn approving_a_requisition_never_counts_a_limit(_app: Application) -> laravel::Result<()> {
    let Setup { s, bolt, .. } = setup().await?;
    // A Purchase: Manager whose PO limit is tiny: it doesn't apply to requisitions.
    set_approval_limit(&s.alpha, "purchase_manager", Some("1")).await?;
    let manager = member_in(&s.alpha, "Pam Purchase", "pam@requisitions.test", &["purchase_manager"]).await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@requisitions.test", &["inventory_user"]).await?;
    let draft = requisition(&s.alpha, &keeper, vec![req_line(&bolt, "100000")]).await?;

    assert_eq!(draft.stage(), Stage::Draft);
    assert_eq!(draft.amount().await?, Decimal::default());
    assert_eq!(draft.not_ready().await?, None);
    let empty = requisition(&s.alpha, &keeper, vec![]).await?;
    assert_eq!(empty.not_ready().await?, Some("Add a line first."));

    let huge: Decimal = "999999999999.99".parse().expect("an amount");
    for amount in [Decimal::default(), huge.clone()] {
        let reasons = approvals::reasons(&manager, &s.alpha, &draft, &amount, None).await?;
        assert!(reasons.is_empty(), "{reasons:?}");
    }
    // Someone who can't approve reads why, never "over limit".
    let reasons = approvals::reasons(&keeper, &s.alpha, &draft, &huge, None).await?;
    let codes: Vec<&str> = reasons.iter().map(|reason| reason.code.as_str()).collect();
    assert_eq!(codes, [approvals::NO_PERMISSION, approvals::OWN_DOCUMENT]);
    assert_eq!(reasons[0].text, "You can't approve requisitions");
    assert_eq!(reasons[1].text, "Your own requisition");
    let eligible: Vec<String> = approvals::eligible_approvers(&s.alpha, &draft, &huge, Some(keeper.id))
        .await?
        .into_iter()
        .map(|user| user.name)
        .collect();
    assert_eq!(eligible, ["Pam Purchase"]);

    // The keeper asks; the request stores no amount and no limit reason.
    let submitted = approvals::submit::<Requisition>(&keeper, &s.alpha, draft.id, Request::default()).await?;
    match submitted {
        Submitted::Requested { notified, nobody } => {
            assert_eq!(notified, ["Pam Purchase"]);
            assert_eq!(nobody, None);
        }
        other => panic!("expected a request, got {other:?}"),
    }
    let waiting = reload(&draft).await;
    assert_eq!(waiting.state, RequisitionState::ToApprove);
    let approval = Approval::find_or_fail(waiting.approval_id.expect("an approval")).await?;
    assert_eq!(approval.record_type, RecordType::Requisition);
    assert_eq!(approval.amount, Decimal::default());
    assert!(
        approval
            .reasons
            .0
            .iter()
            .all(|reason| reason.code != approvals::OVER_LIMIT)
    );
    assert!(
        entries("requisition", draft.id)
            .await?
            .iter()
            .any(|log| log.event == "requisition.approval_requested")
    );

    // The manager approves it whatever their PO limit, and the editors are emptied.
    let approved = approvals::approve::<Requisition>(&manager, &s.alpha, draft.id, Some(approval.id)).await?;
    assert_eq!(approved.state, RequisitionState::Approved);
    assert!(approved.approved_at.is_some());
    assert!(approved.editor_ids.0.is_empty());
    assert_eq!(
        Approval::find_or_fail(approval.id).await?.state,
        ApprovalState::Approved
    );
    assert_eq!(approved.stage(), Stage::Approved);

    // A requisition elsewhere can't be reached through approvals.
    let beta_draft = requisition(&s.beta, &s.beta_user, vec![req_line(&bolt, "1")]).await?;
    let refused = approvals::submit::<Requisition>(&manager, &s.alpha, beta_draft.id, Request::default())
        .await
        .expect_err("refused");
    assert_eq!(refused.status(), 404);

    Ok(())
}

#[laravel::test]
async fn refusing_a_requisition_needs_requisitions_reject(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let keeper = member_in(&s.alpha, "Kim Keeper", "kim@requisitions.test", &["inventory_user"]).await?;
    let manager = member_in(&s.alpha, "Pam Purchase", "pam@requisitions.test", &["purchase_manager"]).await?;
    let approver = member_in(&s.alpha, "Ari Approver", "ari@requisitions.test", &["purchase_manager"]).await?;
    override_access(&s.alpha, &approver, &[(Permission::RequisitionsReject, false)]).await?;
    let draft = requisition(&s.alpha, &keeper, vec![req_line(&bolt, "1").from(&acme)]).await?;
    approvals::submit::<Requisition>(&keeper, &s.alpha, draft.id, Request::default()).await?;
    let seen = reload(&draft).await.approval_id;

    let refused = approvals::refuse::<Requisition>(&approver, &s.alpha, draft.id, seen, "Too many")
        .await
        .expect_err("refused");
    assert_eq!(refused.status(), 403);
    assert_eq!(reload(&draft).await.state, RequisitionState::ToApprove);

    let back = approvals::refuse::<Requisition>(&manager, &s.alpha, draft.id, seen, "Too many").await?;
    assert_eq!(back.state, RequisitionState::Draft);
    assert!(
        entries("requisition", draft.id)
            .await?
            .iter()
            .any(|log| log.event == "requisition.refused")
    );

    Ok(())
}

#[laravel::test]
async fn approved_requisition_helper_gives_an_approved_draft_without_editors(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let approved = approved_requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "3").from(&acme)]).await?;
    let saved = reload(&approved).await;
    assert_eq!(saved.state, RequisitionState::Approved);
    assert!(saved.approved_at.is_some());
    assert!(saved.editor_ids.0.is_empty());
    let lines = lines_of(&saved).await?;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].supplier_id, Some(acme.id));
    assert_eq!(lines[0].unit_id, bolt.purchase_unit_id);
    assert_eq!(lines[0].quantity, Decimal::from(3));
    assert_eq!(lines[0].purchase_order_line_id, None);

    Ok(())
}
