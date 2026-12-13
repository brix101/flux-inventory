//! Sprint 17 slice A2: the requisition page (create, store, edit, update), Cancel and Back to
//! draft, with company isolation, permissions, history, the supplier hidden without
//! `suppliers:view` (page, History, Audit log and its export) and attaching files with only
//! `requisitions:edit`.

use crate::support::{
    TwoCompanies, approved_requisition, assert_cannot_reach, entries, member_in, override_access, page_history, pdf,
    product, req_line, requisition, supplier, two_companies,
};
use app::access::Permission;
use app::approvals::{self, Approvable};
use app::audit;
use app::export::Cell;
use app::http::handlers::settings::audit_exports;
use app::http::handlers::settings::audit_logs::{AuditFilters, Visible};
use app::models::{
    Attachment, CompanyPartner, Partner, Product, ProductType, Requisition, RequisitionLine, RequisitionState, Unit,
    User,
};
use app::records::RecordType;
use laravel::http::client::Attachment as File;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::ToSpan;
use laravel::queue;
use laravel::storage;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// Alpha and Beta; in Alpha a buyer (Purchase: User, sees suppliers), Ivy who asks for stock
/// (Inventory: User, no suppliers), a manager (Purchase: Manager: fulfil, cancel); Acme Supply,
/// a Hex bolt M8 in pcs and a "Box of 100" unit.
struct Setup {
    s: TwoCompanies,
    buyer: User,
    ivy: User,
    manager: User,
    acme: Partner,
    bolt: Product,
    box_of_100: Unit,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let buyer = member_in(&s.alpha, "Bo Buyer", "bo@buyer.test", &["purchase_user"]).await?;
    let ivy = member_in(&s.alpha, "Ivy Inventory", "ivy@inventory.test", &["inventory_user"]).await?;
    let manager = member_in(&s.alpha, "Max Manager", "max@manager.test", &["purchase_manager"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    Ok(Setup {
        s,
        buyer,
        ivy,
        manager,
        acme,
        bolt,
        box_of_100,
    })
}

fn line(product: &Product, quantity: &str) -> Value {
    json!({
        "id": null,
        "product_id": product.id,
        "quantity": quantity,
        "unit_id": product.purchase_unit_id,
        "note": null,
    })
}

fn form(lines: Vec<Value>) -> Value {
    json!({ "needed_by": null, "reason": null, "lines": lines })
}

/// The form of a saved requisition as its page sends it, every line with its id and supplier,
/// and the version the page showed.
async fn saved_form(requisition: &Requisition) -> laravel::Result<Value> {
    let requisition = Requisition::find_or_fail(requisition.id).await?;
    let lines: Vec<Value> = lines_of(&requisition)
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
        "needed_by": requisition.needed_by.map(|date| date.to_string()),
        "reason": requisition.reason,
        "lines": lines,
        "version": requisition.version(),
    }))
}

async fn lines_of(requisition: &Requisition) -> laravel::Result<Vec<RequisitionLine>> {
    RequisitionLine::query()
        .filter(RequisitionLine::requisition_id.eq(requisition.id))
        .order_by(RequisitionLine::position)
        .get()
        .await
}

async fn reload(requisition: &Requisition) -> Requisition {
    Requisition::find_or_fail(requisition.id)
        .await
        .expect("the requisition")
}

async fn latest(company_id: i64) -> laravel::Result<Requisition> {
    Requisition::query()
        .filter(Requisition::company_id.eq(company_id))
        .order_by(Requisition::id.desc())
        .first_or_fail()
        .await
}

async fn set_state(requisition: &Requisition, state: RequisitionState) -> laravel::Result<Requisition> {
    let mut requisition = reload(requisition).await;
    audit::transaction(async || {
        let now = Some(laravel::now().timestamp());
        update!(requisition {
            state: state,
            approved_at: matches!(state, RequisitionState::Approved | RequisitionState::Ordered)
                .then_some(now)
                .flatten(),
            ordered_at: (state == RequisitionState::Ordered).then_some(now).flatten(),
            cancelled_at: (state == RequisitionState::Cancelled).then_some(now).flatten(),
        })
        .await
    })
    .await?;
    Ok(requisition)
}

fn url(requisition: &Requisition) -> String {
    format!("/alpha/requisitions/{}", requisition.id)
}

fn mid_december(app: &Application) {
    app.travel_to("2026-12-11T02:00:00Z".parse::<Timestamp>().expect("a time"));
}

/// The fields of every change in these History entries of `record_type`.
fn fields_of(history: &[Value], record_type: &str) -> Vec<String> {
    history
        .iter()
        .filter(|entry| entry["recordType"] == record_type)
        .flat_map(|entry| entry["changes"].as_array().cloned().unwrap_or_default())
        .filter_map(|change| change["field"].as_str().map(str::to_owned))
        .collect()
}

// --- Creating ------------------------------------------------------------------------------------

#[laravel::test]
async fn creating_gives_the_next_req_number_in_each_company(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        acme,
        bolt,
        box_of_100,
        ..
    } = setup().await?;
    mid_december(&app);
    let beta_buyer = member_in(&s.beta, "Ben Buyer", "ben@buyer.test", &["purchase_user"]).await?;

    let page = app.get("/alpha/requisitions/create").acting_as(&buyer).await;
    page.assert_ok()
        .assert_inertia()
        .component("requisitions/Form")
        .equals("can.create", true);

    let mut boxed = line(&bolt, "2.5");
    boxed["unit_id"] = json!(box_of_100.id);
    boxed["supplier_id"] = json!(acme.id);
    boxed["note"] = json!("  For the March job  ");
    let response = app
        .post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(json!({
            "needed_by": "2026-12-20",
            "reason": "  Restock for March  ",
            "lines": [line(&bolt, "5"), boxed],
        }))
        .await;
    let first = latest(s.alpha.id).await?;
    response.assert_redirect_to(format!("/alpha/requisitions/{}", first.id));
    assert_eq!(first.number, "REQ2600001");
    assert_eq!(first.state, RequisitionState::Draft);
    assert_eq!(first.created_by, Some(buyer.id));
    assert_eq!(first.editor_ids.0, vec![buyer.id]);
    assert_eq!(first.reason.as_deref(), Some("Restock for March"));
    assert_eq!(
        first.needed_by.map(|date| date.to_string()).as_deref(),
        Some("2026-12-20")
    );
    let lines = lines_of(&first).await?;
    assert_eq!(lines.len(), 2);
    assert_eq!(
        (lines[0].quantity.clone(), lines[0].unit_id, lines[0].supplier_id),
        (d("5"), bolt.purchase_unit_id, None)
    );
    assert_eq!((lines[1].quantity.clone(), lines[1].unit_id), (d("2.5"), box_of_100.id));
    assert_eq!(lines[1].supplier_id, Some(acme.id));
    assert_eq!(lines[1].note.as_deref(), Some("For the March job"));
    assert_eq!(lines[1].position, 1);

    // Beta counts on its own; a second Alpha one takes the next number.
    app.post("/beta/requisitions")
        .acting_as(&beta_buyer)
        .json(form(vec![line(&bolt, "1")]))
        .await
        .assert_redirect();
    assert_eq!(latest(s.beta.id).await?.number, "REQ2600001");
    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(form(Vec::new()))
        .await
        .assert_redirect();
    assert_eq!(latest(s.alpha.id).await?.number, "REQ2600002");

    // The page shows it, with "[SKU] Name" and the supplier.
    let page = app.get(url(&first)).acting_as(&buyer).await;
    page.assert_ok()
        .assert_inertia()
        .component("requisitions/Form")
        .equals("requisition.number", "REQ2600001")
        .equals("requisition.lines.0.product.label", "[BOLT-M8] Hex bolt M8")
        .equals("requisition.lines.0.quantity", "5.000")
        .equals("requisition.lines.1.supplier.label", "Acme Supply")
        .equals("requisition.version", first.version());

    // The creation and both lines are in its History.
    let history = page_history(&app, &buyer, url(&first)).await;
    assert!(
        history
            .iter()
            .any(|entry| entry["recordType"] == "requisition" && entry["event"] == "created")
    );
    let line_fields = fields_of(&history, "requisition_line");
    assert!(line_fields.contains(&"Quantity".to_owned()));
    assert!(line_fields.contains(&"Supplier".to_owned()));

    Ok(())
}

#[laravel::test]
async fn bad_lines_are_refused_each_by_field(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let litres = Unit::query()
        .filter(Unit::unit_category_id.ne(bolt.unit_category_id))
        .first_or_fail()
        .await?;
    let archived = product(&s.alpha, "Old washer", "OLD-1").await?;
    {
        let mut archived = archived.clone();
        audit::transaction(async || update!(archived { active: false }).await).await?;
    }
    let customer = crate::support::customer(&s.alpha, "Cora Customer").await?;
    let hidden = supplier(&s.alpha, "Hidden Supply").await?;
    audit::transaction(async || {
        create!(CompanyPartner {
            company_id: s.alpha.id,
            partner_id: hidden.id,
            active: false,
        })
        .await
    })
    .await?;

    let mut zero = line(&bolt, "0");
    zero["supplier_id"] = json!(customer.id);
    let mut other_unit = line(&bolt, "1");
    other_unit["unit_id"] = json!(litres.id);
    let mut hidden_supplier = line(&bolt, "1");
    hidden_supplier["supplier_id"] = json!(hidden.id);
    let mut bidi = line(&bolt, "1");
    bidi["note"] = json!("pay \u{202e}me");
    let refused = app
        .post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(form(vec![
            zero,
            other_unit,
            line(&archived, "1"),
            hidden_supplier,
            bidi,
        ]))
        .await;
    refused.assert_invalid(&[
        "lines.0.quantity",
        "lines.0.supplier_id",
        "lines.1.unit_id",
        "lines.2.product_id",
        "lines.3.supplier_id",
        "lines.4.note",
    ]);
    // A contact that isn't a supplier is never named: the buyer may not see customers.
    assert_eq!(refused.json()["errors"]["lines.0.supplier_id"][0], "Pick a supplier.");
    // A fourth decimal is refused by the form's rules, before any line check.
    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(form(vec![line(&bolt, "1"), line(&bolt, "1.2345")]))
        .await
        .assert_invalid(&["lines.1.quantity"]);
    assert_eq!(Requisition::query().count().await?, 0);

    // 201 lines are refused, 200 are fine.
    let many = |count: usize| form((0..count).map(|_| line(&bolt, "1")).collect());
    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(many(201))
        .await
        .assert_invalid(&["lines"]);
    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(many(200))
        .await
        .assert_redirect();

    Ok(())
}

// --- Editing -------------------------------------------------------------------------------------

#[laravel::test]
async fn editing_lines_saves_them_and_adds_the_editor(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        ivy,
        acme,
        bolt,
        ..
    } = setup().await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let draft = requisition(
        &s.alpha,
        &buyer,
        vec![req_line(&bolt, "5").from(&acme), req_line(&nut, "2")],
    )
    .await?;

    // Ivy (no suppliers:view) changes a quantity and adds a line: the supplier stays.
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["quantity"] = json!("7");
    body["lines"][0].as_object_mut().expect("a line").remove("supplier_id");
    body["lines"][1].as_object_mut().expect("a line").remove("supplier_id");
    let mut added = line(&nut, "3");
    added["supplier_id"] = json!(acme.id);
    body["lines"].as_array_mut().expect("lines").push(added);
    app.put(url(&draft)).acting_as(&ivy).json(body).await.assert_redirect();
    let lines = lines_of(&draft).await?;
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].quantity, d("7"));
    assert_eq!(lines[0].supplier_id, Some(acme.id));
    // A supplier sent by someone who can't see suppliers is ignored.
    assert_eq!(lines[2].supplier_id, None);
    assert_eq!(reload(&draft).await.editor_ids.0, vec![buyer.id, ivy.id]);

    // A move alone, or a header change, isn't a line change.
    let manager = member_in(&s.alpha, "Ed Editor", "ed@editor.test", &["purchase_user"]).await?;
    let mut body = saved_form(&draft).await?;
    body["lines"].as_array_mut().expect("lines").swap(0, 1);
    body["reason"] = json!("Moved");
    app.put(url(&draft))
        .acting_as(&manager)
        .json(body)
        .await
        .assert_redirect();
    let moved = reload(&draft).await;
    assert_eq!(moved.editor_ids.0, vec![buyer.id, ivy.id]);
    assert_eq!(moved.reason.as_deref(), Some("Moved"));
    assert_eq!(lines_of(&draft).await?[0].product_id, nut.id);

    // Removing a line is one.
    let mut body = saved_form(&draft).await?;
    body["lines"].as_array_mut().expect("lines").pop();
    app.put(url(&draft))
        .acting_as(&manager)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(lines_of(&draft).await?.len(), 2);
    assert_eq!(reload(&draft).await.editor_ids.0, vec![buyer.id, ivy.id, manager.id]);

    // A line of another requisition is refused.
    let other = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["id"] = json!(lines_of(&other).await?[0].id);
    app.put(url(&draft))
        .acting_as(&manager)
        .json(body)
        .await
        .assert_invalid(&["lines.0.id"]);

    // Every change is in History, a line removal too.
    let history = page_history(&app, &buyer, url(&draft)).await;
    assert!(
        history
            .iter()
            .any(|entry| entry["recordType"] == "requisition_line" && entry["event"] == "deleted")
    );
    assert!(fields_of(&history, "requisition").contains(&"Purpose".to_owned()));

    Ok(())
}

#[laravel::test]
async fn a_stale_page_is_refused_and_a_line_only_save_moves_the_version(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;
    let opened = saved_form(&draft).await?;

    // Someone saves only a line in between: the version moves.
    let before = reload(&draft).await.version();
    app.travel(1.seconds());
    let mut other = saved_form(&draft).await?;
    other["lines"][0]["quantity"] = json!("6");
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(other)
        .await
        .assert_redirect();
    assert_ne!(reload(&draft).await.version(), before);

    // The first page's save is refused, and changes nothing.
    let mut stale = opened.clone();
    stale["lines"][0]["quantity"] = json!("9");
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(stale)
        .await
        .assert_invalid(&["state"]);
    assert_eq!(lines_of(&draft).await?[0].quantity, d("6"));

    // From a fresh page it saves.
    let mut fresh = saved_form(&draft).await?;
    fresh["lines"][0]["quantity"] = json!("9");
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(fresh)
        .await
        .assert_redirect();
    assert_eq!(lines_of(&draft).await?[0].quantity, d("9"));

    Ok(())
}

#[laravel::test]
async fn waiting_and_approved_lines_are_read_only_but_a_fulfiller_may_change_suppliers(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        manager,
        acme,
        bolt,
        ..
    } = setup().await?;
    let zenith = supplier(&s.alpha, "Zenith Parts").await?;

    // Waiting for approval: nobody saves it.
    let waiting = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5").from(&acme)]).await?;
    approvals::submit::<Requisition>(&buyer, &s.alpha, waiting.id, approvals::Request::default()).await?;
    assert_eq!(reload(&waiting).await.state, RequisitionState::ToApprove);
    let mut body = saved_form(&waiting).await?;
    body["lines"][0]["supplier_id"] = json!(zenith.id);
    app.put(url(&waiting))
        .acting_as(&manager)
        .json(body)
        .await
        .assert_invalid(&["state"]);

    // Approved: the buyer (no fulfil) is refused; the manager may only change suppliers.
    let approved = approved_requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5").from(&acme)]).await?;
    let mut body = saved_form(&approved).await?;
    body["lines"][0]["supplier_id"] = json!(zenith.id);
    app.put(url(&approved))
        .acting_as(&buyer)
        .json(body.clone())
        .await
        .assert_forbidden();
    let mut quantity = body.clone();
    quantity["lines"][0]["quantity"] = json!("6");
    app.put(url(&approved))
        .acting_as(&manager)
        .json(quantity)
        .await
        .assert_invalid(&["state"]);
    let mut added = body.clone();
    added["lines"].as_array_mut().expect("lines").push(line(&bolt, "1"));
    app.put(url(&approved))
        .acting_as(&manager)
        .json(added)
        .await
        .assert_invalid(&["state"]);
    let mut header = body.clone();
    header["reason"] = json!("Changed");
    app.put(url(&approved))
        .acting_as(&manager)
        .json(header)
        .await
        .assert_invalid(&["state"]);

    let before = reload(&approved).await.version();
    app.travel(1.seconds());
    app.put(url(&approved))
        .acting_as(&manager)
        .json(body)
        .await
        .assert_redirect();
    let saved = reload(&approved).await;
    assert_eq!(saved.state, RequisitionState::Approved);
    assert_eq!(lines_of(&approved).await?[0].supplier_id, Some(zenith.id));
    assert_eq!(lines_of(&approved).await?[0].quantity, d("5"));
    // A line-only save moves the version, so a page still showing Acme is stale.
    assert_ne!(saved.version(), before);
    // Picking suppliers after approval doesn't make the requisition the fulfiller's own
    // (decided 2026-12-13).
    assert!(saved.editor_ids.0.is_empty());
    let history = page_history(&app, &manager, url(&approved)).await;
    assert!(history.iter().any(|entry| {
        entry["recordType"] == "requisition_line"
            && entry["changes"].as_array().is_some_and(|changes| {
                changes
                    .iter()
                    .any(|c| c["field"] == "Supplier" && c["new"] == "Zenith Parts")
            })
    }));

    Ok(())
}

#[laravel::test]
async fn ordered_and_cancelled_requisitions_are_read_only(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        manager,
        acme,
        bolt,
        ..
    } = setup().await?;

    for state in [RequisitionState::Ordered, RequisitionState::Cancelled] {
        let closed = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5").from(&acme)]).await?;
        let closed = set_state(&closed, state).await?;
        let body = saved_form(&closed).await?;
        app.put(url(&closed))
            .acting_as(&manager)
            .json(body)
            .await
            .assert_invalid(&["state"]);
        app.post(format!("{}/cancellation", url(&closed)))
            .acting_as(&manager)
            .json(json!({ "reason": null }))
            .await
            .assert_invalid(&["state"]);
        app.post(format!("{}/draft", url(&closed)))
            .acting_as(&manager)
            .json(json!({}))
            .await
            .assert_invalid(&["state"]);
        assert_eq!(reload(&closed).await.state, state);
        assert_eq!(lines_of(&closed).await?[0].quantity, d("5"));
    }

    Ok(())
}

// --- Cancel and Back to draft ----------------------------------------------------------------------

#[laravel::test]
async fn cancel_needs_its_permission_and_writes_its_entry(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        manager,
        bolt,
        ..
    } = setup().await?;

    // From draft, with a reason.
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;
    app.post(format!("{}/cancellation", url(&draft)))
        .acting_as(&buyer)
        .json(json!({ "reason": null }))
        .await
        .assert_forbidden();
    app.post(format!("{}/cancellation", url(&draft)))
        .acting_as(&manager)
        .json(json!({ "reason": "  Not needed  " }))
        .await
        .assert_redirect();
    let cancelled = reload(&draft).await;
    assert_eq!(cancelled.state, RequisitionState::Cancelled);
    assert_eq!(cancelled.cancel_reason.as_deref(), Some("Not needed"));
    assert_eq!(cancelled.cancelled_by, Some(manager.id));
    let logged = entries(Requisition::RECORD_TYPE, draft.id).await?;
    assert_eq!(
        logged.last().map(|entry| entry.event.as_str()),
        Some("requisition.cancelled")
    );

    // While waiting: its open request is withdrawn with it.
    let waiting = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;
    approvals::submit::<Requisition>(&buyer, &s.alpha, waiting.id, approvals::Request::default()).await?;
    app.post(format!("{}/cancellation", url(&waiting)))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(reload(&waiting).await.state, RequisitionState::Cancelled);
    let logged = entries(Requisition::RECORD_TYPE, waiting.id).await?;
    let last = logged.last().expect("an entry");
    assert_eq!(last.event, "requisition.cancelled");
    assert!(last.changes.0.iter().any(|change| change.field == "Approval request"));

    // Approved can be cancelled too.
    let approved = approved_requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;
    app.post(format!("{}/cancellation", url(&approved)))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(reload(&approved).await.state, RequisitionState::Cancelled);

    Ok(())
}

#[laravel::test]
async fn back_to_draft_needs_edit_and_writes_its_entry(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    let approved = approved_requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;

    app.post(format!("{}/draft", url(&approved)))
        .acting_as(&viewer)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.post(format!("{}/draft", url(&approved)))
        .acting_as(&buyer)
        .json(json!({}))
        .await
        .assert_redirect();
    let draft = reload(&approved).await;
    assert_eq!(draft.state, RequisitionState::Draft);
    assert_eq!(draft.approved_at, None);
    let logged = entries(Requisition::RECORD_TYPE, approved.id).await?;
    assert_eq!(
        logged.last().map(|entry| entry.event.as_str()),
        Some("requisition.reset_to_draft")
    );

    // Already a draft.
    app.post(format!("{}/draft", url(&approved)))
        .acting_as(&buyer)
        .json(json!({}))
        .await
        .assert_invalid(&["state"]);

    Ok(())
}

// --- Isolation and permissions ---------------------------------------------------------------------

#[laravel::test]
async fn alpha_users_never_reach_betas_requisition(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        manager,
        bolt,
        ..
    } = setup().await?;
    let beta_buyer = member_in(&s.beta, "Ben Buyer", "ben@buyer.test", &["purchase_manager"]).await?;
    let theirs = requisition(&s.beta, &beta_buyer, vec![req_line(&bolt, "5")]).await?;
    let mine = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;
    let beta_url = format!("/beta/requisitions/{}", theirs.id);

    assert_cannot_reach(&app, &manager, &beta_url).await;
    // Beta's id under Alpha's code isn't found either.
    assert_cannot_reach(&app, &manager, &format!("/alpha/requisitions/{}", theirs.id)).await;
    for (method, path) in [
        ("put", beta_url.clone()),
        ("put", format!("/alpha/requisitions/{}", theirs.id)),
        ("post", format!("{beta_url}/cancellation")),
        ("post", format!("/alpha/requisitions/{}/cancellation", theirs.id)),
        ("post", format!("/alpha/requisitions/{}/draft", theirs.id)),
    ] {
        let request = if method == "put" {
            app.put(&path)
        } else {
            app.post(&path)
        };
        let status = request
            .acting_as(&manager)
            .json(saved_form(&theirs).await?)
            .await
            .status()
            .as_u16();
        assert!(status == 403 || status == 404, "{method} {path} gave {status}");
    }
    assert_eq!(reload(&theirs).await.state, RequisitionState::Draft);

    // Lines of Alpha's own requisition can't be moved onto Beta's, nor Beta's into Alpha's.
    let mut body = saved_form(&mine).await?;
    body["lines"][0]["id"] = json!(lines_of(&theirs).await?[0].id);
    app.put(url(&mine))
        .acting_as(&manager)
        .json(body)
        .await
        .assert_invalid(&["lines.0.id"]);

    Ok(())
}

#[laravel::test]
async fn without_requisitions_view_the_page_is_403(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let seller = member_in(&s.alpha, "Sid Sales", "sid@sales.test", &["sales_own"]).await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;

    app.get(url(&draft)).acting_as(&seller).await.assert_forbidden();
    app.get("/alpha/requisitions/create")
        .acting_as(&seller)
        .await
        .assert_forbidden();

    // View only: the page opens, nothing saves.
    let page = app.get(url(&draft)).acting_as(&viewer).await;
    page.assert_ok()
        .assert_inertia()
        .equals("can.edit", false)
        .equals("can.cancel", false)
        .equals("canAttach", false);
    app.get("/alpha/requisitions/create")
        .acting_as(&viewer)
        .await
        .assert_forbidden();
    app.post("/alpha/requisitions")
        .acting_as(&viewer)
        .json(form(Vec::new()))
        .await
        .assert_forbidden();
    app.put(url(&draft))
        .acting_as(&viewer)
        .json(saved_form(&draft).await?)
        .await
        .assert_forbidden();

    Ok(())
}

// --- Suppliers hidden without suppliers:view -------------------------------------------------------

#[laravel::test]
async fn the_supplier_is_left_out_without_suppliers_view(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        ivy,
        acme,
        bolt,
        ..
    } = setup().await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5").from(&acme)]).await?;
    // A supplier-only change too, as its own entry.
    let zenith = supplier(&s.alpha, "Zenith Parts").await?;
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["supplier_id"] = json!(zenith.id);
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();

    let theirs = app.get(url(&draft)).acting_as(&ivy).await;
    let page = theirs.assert_ok().assert_inertia();
    let first_line = page.prop("requisition.lines.0").cloned().expect("a line");
    assert!(first_line.get("supplier").is_none(), "no supplier key: {first_line}");
    assert!(page.prop("requisition.lines.0.quantity").is_some());

    let mine = app.get(url(&draft)).acting_as(&buyer).await;
    mine.assert_ok()
        .assert_inertia()
        .equals("requisition.lines.0.supplier.label", "Zenith Parts");

    // History: the buyer sees both supplier changes; Ivy sees neither, but still the line.
    let history = page_history(&app, &buyer, url(&draft)).await;
    assert_eq!(
        fields_of(&history, "requisition_line")
            .iter()
            .filter(|field| *field == "Supplier")
            .count(),
        2
    );
    let history = page_history(&app, &ivy, url(&draft)).await;
    let fields = fields_of(&history, "requisition_line");
    assert!(!fields.contains(&"Supplier".to_owned()));
    assert!(fields.contains(&"Quantity".to_owned()));
    assert!(
        !history
            .to_vec()
            .iter()
            .any(|entry| entry.to_string().contains("Acme Supply"))
    );

    Ok(())
}

/// The Audit log page (as a request) and its export's sheet, for `user`, at
/// `?record_type=requisition_line`: every line entry with its changes.
async fn audit_rows(app: &Application, user: &User, s: &TwoCompanies) -> laravel::Result<(Vec<Value>, Vec<String>)> {
    let response = app
        .get("/alpha/settings/audit?record_type=requisition_line")
        .acting_as(user)
        .await;
    let rows = response
        .assert_ok()
        .assert_inertia()
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let filters: AuditFilters = serde_json::from_value(json!({ "record_type": "requisition_line" })).expect("filters");
    let sheet = audit_exports::sheet(&s.alpha, &filters, Visible::to(user, &s.alpha).await?).await?;
    let changes = sheet
        .rows
        .iter()
        .map(|row| match &row[5] {
            Cell::Text(text) => text.clone(),
            _ => String::new(),
        })
        .collect();
    Ok((rows, changes))
}

#[laravel::test]
async fn the_audit_log_and_its_export_hide_line_suppliers_without_suppliers_view(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    // Audit log readers with requisitions:view, one without suppliers:view.
    let auditor = member_in(
        &s.alpha,
        "Aud Itor",
        "aud@itor.test",
        &["settings_admin", "inventory_user"],
    )
    .await?;
    let full = member_in(
        &s.alpha,
        "Ful Auditor",
        "ful@itor.test",
        &["settings_admin", "purchase_user"],
    )
    .await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5").from(&acme)]).await?;
    let zenith = supplier(&s.alpha, "Zenith Parts").await?;
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["supplier_id"] = json!(zenith.id);
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();

    // With suppliers:view: the line's creation and the supplier-only change, both naming suppliers.
    let (rows, changes) = audit_rows(&app, &full, &s).await?;
    assert_eq!(rows.len(), 2);
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().any(|text| text.contains("Acme Supply")));
    assert!(changes.iter().any(|text| text.contains("Zenith Parts")));

    // Without: the creation keeps its other changes but loses Supplier, and the supplier-only
    // change is left out entirely, on the page and in the export.
    let (rows, changes) = audit_rows(&app, &auditor, &s).await?;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["event"], "created");
    let fields: Vec<&str> = rows[0]["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .filter_map(|change| change["field"].as_str())
        .collect();
    assert!(fields.contains(&"Quantity"));
    assert!(!fields.contains(&"Supplier"));
    assert_eq!(changes.len(), 1);
    assert!(!changes[0].contains("Supplier"), "{}", changes[0]);
    assert!(!changes[0].contains("Acme Supply") && !changes[0].contains("Zenith Parts"));

    Ok(())
}

// --- Notes with files -------------------------------------------------------------------------------

#[laravel::test]
async fn someone_with_only_requisitions_edit_attaches_a_file(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let Setup { s, ivy, bolt, .. } = setup().await?;
    let mine = requisition(&s.alpha, &ivy, vec![req_line(&bolt, "5")]).await?;

    let page = app.get(url(&mine)).acting_as(&ivy).await;
    page.assert_ok().assert_inertia().equals("canAttach", true);

    app.post("/alpha/attachments")
        .acting_as(&ivy)
        .header("accept", "application/json")
        .form([
            ("record_type", "requisition".to_owned()),
            ("record_id", mine.id.to_string()),
            ("body", "The quote".to_owned()),
        ])
        .attach("files[]", File::from_data(pdf(), "quote.pdf"))
        .await
        .assert_redirect();
    let attached = Attachment::query()
        .filter(Attachment::record_id.eq(mine.id) & Attachment::company_id.eq(s.alpha.id))
        .get()
        .await?;
    assert_eq!(attached.len(), 1);
    assert_eq!(attached[0].record_type, RecordType::Requisition);

    Ok(())
}

#[laravel::test]
async fn a_service_product_is_refused_on_a_line(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let delivery = create!(Product::factory() {
        name: "Delivery",
        sku: "SV-1",
        owner_company: &s.alpha,
        product_type: ProductType::Service,
    })
    .await?;

    let response = app
        .post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(form(vec![line(&bolt, "1"), line(&delivery, "1")]))
        .await;
    assert_eq!(
        response.json()["errors"]["lines.1.product_id"][0],
        "Delivery is a service: only stocked products can be requested."
    );
    response.assert_invalid(&["lines.1.product_id"]);
    assert_eq!(Requisition::query().count().await?, 0);

    // Nor can a saved line become one.
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["product_id"] = json!(delivery.id);
    body["lines"][0]["unit_id"] = json!(delivery.purchase_unit_id);
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.0.product_id"]);
    assert_eq!(lines_of(&draft).await?[0].product_id, bolt.id);

    Ok(())
}

#[laravel::test]
async fn a_cancellation_reason_is_at_most_500_characters(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        manager,
        bolt,
        ..
    } = setup().await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;

    app.post(format!("{}/cancellation", url(&draft)))
        .acting_as(&manager)
        .json(json!({ "reason": "x".repeat(501) }))
        .await
        .assert_invalid(&["reason"]);
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);

    app.post(format!("{}/cancellation", url(&draft)))
        .acting_as(&manager)
        .json(json!({ "reason": "é".repeat(500) }))
        .await
        .assert_redirect();
    let cancelled = reload(&draft).await;
    assert_eq!(cancelled.state, RequisitionState::Cancelled);
    assert_eq!(cancelled.cancel_reason.map(|reason| reason.chars().count()), Some(500));

    Ok(())
}

/// The Audit log's user filter, as `user` sees it: the names offered.
async fn audit_users(app: &Application, user: &User) -> Vec<String> {
    let response = app.get("/alpha/settings/audit").acting_as(user).await;
    response
        .assert_ok()
        .assert_inertia()
        .prop("users")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|option| option["label"].as_str().map(str::to_owned))
        .collect()
}

#[laravel::test]
async fn someone_who_only_changed_line_suppliers_is_no_audit_filter_without_suppliers_view(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let auditor = member_in(
        &s.alpha,
        "Aud Itor",
        "aud@itor.test",
        &["settings_admin", "inventory_user"],
    )
    .await?;
    let full = member_in(
        &s.alpha,
        "Ful Auditor",
        "ful@itor.test",
        &["settings_admin", "purchase_user"],
    )
    .await?;
    // Sam's only entry in Alpha's log is a line's supplier change.
    let sam = member_in(&s.alpha, "Sam Sourcer", "sam@sourcer.test", &["purchase_user"]).await?;
    // Bo creates it through the page, so his entries name him.
    let mut first = line(&bolt, "5");
    first["supplier_id"] = json!(acme.id);
    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(form(vec![first]))
        .await
        .assert_redirect();
    let draft = latest(s.alpha.id).await?;
    let zenith = supplier(&s.alpha, "Zenith Parts").await?;
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["supplier_id"] = json!(zenith.id);
    app.put(url(&draft)).acting_as(&sam).json(body).await.assert_redirect();
    let sams: Vec<String> = crate::support::entries(RequisitionLine::RECORD_TYPE, lines_of(&draft).await?[0].id)
        .await?
        .into_iter()
        .filter(|entry| entry.user_id == Some(sam.id))
        .map(|entry| entry.event)
        .collect();
    assert_eq!(sams, ["updated"]);
    // Sam's save also touched the requisition, but wrote no entry of its own for it.
    assert!(
        !crate::support::entries(Requisition::RECORD_TYPE, draft.id)
            .await?
            .iter()
            .any(|entry| entry.user_id == Some(sam.id))
    );

    assert!(audit_users(&app, &full).await.contains(&"Sam Sourcer".to_owned()));
    let offered = audit_users(&app, &auditor).await;
    assert!(!offered.contains(&"Sam Sourcer".to_owned()), "{offered:?}");
    assert!(offered.contains(&"Bo Buyer".to_owned()));

    Ok(())
}

// --- Fix round 1 ---------------------------------------------------------------------------------

#[laravel::test]
async fn a_draft_save_without_lines_is_refused_and_a_kept_archived_product_stays(
    app: Application,
) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1"), req_line(&washer, "2")]).await?;

    let mut no_lines = saved_form(&draft).await?;
    no_lines.as_object_mut().expect("a form").remove("lines");
    let refused = app.put(url(&draft)).acting_as(&buyer).json(no_lines).await;
    refused.assert_invalid(&["state"]);
    assert_eq!(
        refused.json()["errors"]["state"][0],
        format!("Reload {} to edit its lines.", draft.number)
    );
    assert_eq!(lines_of(&draft).await?.len(), 2);

    // The bolt is archived since: its line keeps it and may change quantity.
    let mut archived = bolt.clone();
    audit::transaction(async || update!(archived { active: false }).await).await?;
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["quantity"] = json!("3");
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body.clone())
        .await
        .assert_redirect();
    assert_eq!(lines_of(&draft).await?[0].quantity, d("3"));
    // The washer line can't switch to it.
    let mut body = saved_form(&draft).await?;
    body["lines"][1]["product_id"] = json!(bolt.id);
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.1.product_id"]);
    assert_eq!(lines_of(&draft).await?[1].product_id, washer.id);

    Ok(())
}

#[laravel::test]
async fn an_approved_line_whose_product_became_a_service_still_takes_a_supplier(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        manager,
        bolt,
        ..
    } = setup().await?;
    let zenith = supplier(&s.alpha, "Zenith Parts").await?;
    let approved = approved_requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;
    let mut service = bolt.clone();
    audit::transaction(async || {
        update!(service {
            product_type: ProductType::Service
        })
        .await
    })
    .await?;

    let mut body = saved_form(&approved).await?;
    body["lines"][0]["supplier_id"] = json!(zenith.id);
    app.put(url(&approved))
        .acting_as(&manager)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(lines_of(&approved).await?[0].supplier_id, Some(zenith.id));

    Ok(())
}

#[laravel::test]
async fn a_line_keeps_an_archived_supplier_but_another_line_cannot_pick_it(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let draft = requisition(
        &s.alpha,
        &buyer,
        vec![req_line(&bolt, "1").from(&acme), req_line(&washer, "1")],
    )
    .await?;
    let mut archived = acme.clone();
    audit::transaction(async || update!(archived { active: false }).await).await?;

    let mut body = saved_form(&draft).await?;
    body["lines"][1]["supplier_id"] = json!(acme.id);
    let refused = app.put(url(&draft)).acting_as(&buyer).json(body).await;
    refused.assert_invalid(&["lines.1.supplier_id"]);
    assert!(refused.json()["errors"].get("lines.0.supplier_id").is_none());
    assert_eq!(
        refused.json()["errors"]["lines.1.supplier_id"][0],
        "Acme Supply is archived."
    );

    let mut body = saved_form(&draft).await?;
    body["lines"][0]["quantity"] = json!("2");
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(lines_of(&draft).await?[0].supplier_id, Some(acme.id));

    Ok(())
}

#[laravel::test]
async fn every_save_needs_requisitions_view(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let blind = member_in(&s.alpha, "Pat Blind", "pat@blind.test", &["purchase_manager"]).await?;
    override_access(&s.alpha, &blind, &[(Permission::RequisitionsView, false)]).await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;
    let approved = approved_requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;

    app.post("/alpha/requisitions")
        .acting_as(&blind)
        .json(form(vec![line(&bolt, "1")]))
        .await
        .assert_forbidden();
    app.put(url(&draft))
        .acting_as(&blind)
        .json(saved_form(&draft).await?)
        .await
        .assert_forbidden();
    app.post(format!("{}/cancellation", url(&draft)))
        .acting_as(&blind)
        .json(json!({ "reason": null }))
        .await
        .assert_forbidden();
    app.post(format!("{}/draft", url(&approved)))
        .acting_as(&blind)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.get("/alpha/requisitions/create")
        .acting_as(&blind)
        .await
        .assert_forbidden();
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);
    assert_eq!(reload(&approved).await.state, RequisitionState::Approved);
    assert_eq!(Requisition::query().count().await?, 2);

    Ok(())
}

#[laravel::test]
async fn purchase_order_links_need_purchase_orders_view(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let no_orders = member_in(&s.alpha, "Nia NoOrders", "nia@orders.test", &["purchase_user"]).await?;
    override_access(&s.alpha, &no_orders, &[(Permission::PurchaseOrdersView, false)]).await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;

    let theirs = app.get(url(&draft)).acting_as(&no_orders).await;
    let page = theirs.assert_ok().assert_inertia();
    let detail = page.prop("requisition").cloned().expect("the requisition");
    assert!(
        detail.get("purchaseOrders").is_none(),
        "no purchaseOrders key: {detail}"
    );
    let first_line = page.prop("requisition.lines.0").cloned().expect("a line");
    assert!(
        first_line.get("purchaseOrder").is_none(),
        "no purchaseOrder key: {first_line}"
    );

    let mine = app.get(url(&draft)).acting_as(&buyer).await;
    let page = mine.assert_ok().assert_inertia();
    assert_eq!(page.prop("requisition.purchaseOrders").cloned(), Some(json!([])));
    assert_eq!(
        page.prop("requisition.lines.0.purchaseOrder").cloned(),
        Some(Value::Null)
    );

    Ok(())
}

#[laravel::test]
async fn a_save_that_changes_nothing_keeps_the_version(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;
    let before = reload(&draft).await.version();
    app.travel(1.seconds());
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(saved_form(&draft).await?)
        .await
        .assert_redirect();
    assert_eq!(reload(&draft).await.version(), before);

    Ok(())
}
