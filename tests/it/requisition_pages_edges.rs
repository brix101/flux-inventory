//! Sprint 17 slice A2, the tester's edges: Beta's ids in Alpha's saves, one user per permission,
//! line ids from elsewhere, deleting and reordering, 200 vs 201 lines on a save, every state for
//! Save, Cancel and Back to draft, the suppliers kept by someone who can't see them, stale and
//! concurrent saves, no history for no-op and failed saves, and wrong input.

use crate::support::{
    TwoCompanies, approved_requisition, member_in, override_access, product, req_line, requisition, supplier,
    two_companies,
};
use app::access::Permission;
use app::approvals::{self, Approvable};
use app::audit;
use app::models::{
    Approval, AuditLog, CompanyPartner, CompanyProduct, Partner, Product, Requisition, RequisitionLine,
    RequisitionState, Unit, User,
};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::task;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

struct Setup {
    s: TwoCompanies,
    /// Purchase: User: create, edit, sees suppliers; no fulfil or cancel.
    buyer: User,
    /// Inventory: User (like carl): create and edit, no `suppliers:view`.
    ivy: User,
    /// Purchase: Manager: fulfil and cancel too.
    manager: User,
    acme: Partner,
    bolt: Product,
    nut: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let buyer = member_in(&s.alpha, "Bo Buyer", "bo@edges.test", &["purchase_user"]).await?;
    let ivy = member_in(&s.alpha, "Ivy Inventory", "ivy@edges.test", &["inventory_user"]).await?;
    let manager = member_in(&s.alpha, "Max Manager", "max@edges.test", &["purchase_manager"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    Ok(Setup {
        s,
        buyer,
        ivy,
        manager,
        acme,
        bolt,
        nut,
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

/// The form of a saved requisition as its page sends it (with suppliers and the version).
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

fn url(requisition: &Requisition) -> String {
    format!("/alpha/requisitions/{}", requisition.id)
}

async fn audit_count() -> laravel::Result<u64> {
    AuditLog::query().count().await
}

async fn requisition_count() -> laravel::Result<u64> {
    Requisition::query().count().await
}

/// `product` hidden in `company` (Hide here).
async fn hide_product_in(company: &app::models::Company, product: &Product) -> laravel::Result<()> {
    audit::transaction(async || {
        create!(CompanyProduct::factory().for_product(product) {
            company_id: company.id,
            active: false,
        })
        .await
    })
    .await?;
    Ok(())
}

/// `partner` hidden in `company` (Hide here).
async fn hide_partner_in(company: &app::models::Company, partner: &Partner) -> laravel::Result<()> {
    audit::transaction(async || {
        create!(CompanyPartner {
            company_id: company.id,
            partner_id: partner.id,
            active: false,
        })
        .await
    })
    .await?;
    Ok(())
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

// --- Isolation: Beta's ids in Alpha's saves -------------------------------------------------------

#[laravel::test]
async fn betas_hidden_product_and_supplier_and_a_wrong_unit_are_refused_in_alphas_saves(
    app: Application,
) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    // Beta's own product and supplier, both hidden in Alpha; a unit of another category.
    let beta_gear = product(&s.beta, "Beta gear", "BETA-G").await?;
    hide_product_in(&s.alpha, &beta_gear).await?;
    let beta_supply = supplier(&s.beta, "Beta Supply").await?;
    hide_partner_in(&s.alpha, &beta_supply).await?;
    let litres = Unit::query()
        .filter(Unit::unit_category_id.ne(bolt.unit_category_id))
        .first_or_fail()
        .await?;
    // A Beta product not hidden in Alpha is shared: fine.
    let shared = product(&s.beta, "Shared washer", "SH-W").await?;

    let mut beta_supplier_line = line(&bolt, "1");
    beta_supplier_line["supplier_id"] = json!(beta_supply.id);
    let mut wrong_unit = line(&bolt, "1");
    wrong_unit["unit_id"] = json!(litres.id);
    let lines = vec![line(&beta_gear, "1"), beta_supplier_line, wrong_unit];

    let before = audit_count().await?;
    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(form(lines.clone()))
        .await
        .assert_invalid(&["lines.0.product_id", "lines.1.supplier_id", "lines.2.unit_id"]);
    assert_eq!(requisition_count().await?, 0);
    assert_eq!(audit_count().await?, before, "a refused create writes no history");

    // The same on a saved draft: nothing changes, nothing is logged.
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;
    let mut body = saved_form(&draft).await?;
    body["lines"] = json!(lines);
    let before = audit_count().await?;
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.0.product_id", "lines.1.supplier_id", "lines.2.unit_id"]);
    assert_eq!(audit_count().await?, before, "a refused save writes no history");
    let kept = lines_of(&draft).await?;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].product_id, bolt.id);

    // Changing a saved line to Beta's hidden product is refused too.
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["product_id"] = json!(beta_gear.id);
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.0.product_id"]);

    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(form(vec![line(&shared, "1")]))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn ids_that_do_not_exist_are_refused_by_field(app: Application) -> laravel::Result<()> {
    let Setup { buyer, bolt, .. } = setup().await?;
    let mut no_product = line(&bolt, "1");
    no_product["product_id"] = json!(9_999_999);
    let mut no_unit = line(&bolt, "1");
    no_unit["unit_id"] = json!(9_999_999);
    let mut no_supplier = line(&bolt, "1");
    no_supplier["supplier_id"] = json!(9_999_999);
    let mut new_line_with_an_id = line(&bolt, "1");
    new_line_with_an_id["id"] = json!(9_999_999);

    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(form(vec![no_product, no_unit, no_supplier, new_line_with_an_id]))
        .await
        .assert_invalid(&[
            "lines.0.product_id",
            "lines.1.unit_id",
            "lines.2.supplier_id",
            "lines.3.id",
        ]);
    assert_eq!(requisition_count().await?, 0);

    Ok(())
}

// --- Line ids from elsewhere ------------------------------------------------------------------------

#[laravel::test]
async fn line_ids_of_another_requisition_or_company_are_refused_and_move_nothing(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s, buyer, bolt, nut, ..
    } = setup().await?;
    let beta_buyer = member_in(&s.beta, "Ben Buyer", "ben@edges.test", &["purchase_user"]).await?;
    let mine = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;
    let other = requisition(&s.alpha, &buyer, vec![req_line(&nut, "2")]).await?;
    let theirs = requisition(&s.beta, &beta_buyer, vec![req_line(&nut, "3")]).await?;
    let other_line = lines_of(&other).await?[0].id;
    let their_line = lines_of(&theirs).await?[0].id;

    for foreign in [other_line, their_line] {
        // As an extra line, or in place of my own.
        let mut body = saved_form(&mine).await?;
        let mut extra = line(&bolt, "9");
        extra["id"] = json!(foreign);
        body["lines"].as_array_mut().expect("lines").push(extra);
        app.put(url(&mine))
            .acting_as(&buyer)
            .json(body)
            .await
            .assert_invalid(&["lines.1.id"]);
    }
    // The other lines stay where they are, unchanged; mine too.
    let other_lines = lines_of(&other).await?;
    assert_eq!(
        (other_lines[0].id, other_lines[0].quantity.clone()),
        (other_line, d("2"))
    );
    let their_lines = lines_of(&theirs).await?;
    assert_eq!(
        (their_lines[0].id, their_lines[0].quantity.clone()),
        (their_line, d("3"))
    );
    assert_eq!(lines_of(&mine).await?.len(), 1);

    // The same line listed twice is refused.
    let mut body = saved_form(&mine).await?;
    let first = body["lines"][0].clone();
    body["lines"].as_array_mut().expect("lines").push(first);
    app.put(url(&mine))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.1.id"]);
    assert_eq!(lines_of(&mine).await?.len(), 1);

    Ok(())
}

// --- Deleting and reordering ------------------------------------------------------------------------

#[laravel::test]
async fn deleting_and_reordering_lines_keeps_ids_and_positions(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        acme,
        bolt,
        nut,
        ..
    } = setup().await?;
    let washer = product(&s.alpha, "Washer M8", "WSH-M8").await?;
    let draft = requisition(
        &s.alpha,
        &buyer,
        vec![
            req_line(&bolt, "1").from(&acme),
            req_line(&nut, "2"),
            req_line(&washer, "3").with_note("Zinc"),
        ],
    )
    .await?;
    let saved = lines_of(&draft).await?;
    let editor = member_in(&s.alpha, "Ed Editor", "ed@edges.test", &["purchase_user"]).await?;

    // A reorder alone: positions follow the sent order, ids stay, no history, no editor.
    let mut body = saved_form(&draft).await?;
    body["lines"].as_array_mut().expect("lines").reverse();
    let before = audit_count().await?;
    app.put(url(&draft))
        .acting_as(&editor)
        .json(body)
        .await
        .assert_redirect();
    let moved = lines_of(&draft).await?;
    assert_eq!(
        moved.iter().map(|line| line.id).collect::<Vec<_>>(),
        vec![saved[2].id, saved[1].id, saved[0].id]
    );
    assert_eq!(
        moved.iter().map(|line| line.position).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(moved[2].supplier_id, Some(acme.id));
    assert_eq!(moved[0].note.as_deref(), Some("Zinc"));
    assert_eq!(audit_count().await?, before, "a move alone writes no history");
    assert_eq!(reload(&draft).await.editor_ids.0, vec![buyer.id]);

    // Delete the middle line and move the last first: one deletion entry, the editor is added.
    let mut body = saved_form(&draft).await?;
    let lines = body["lines"].as_array().expect("lines").clone();
    body["lines"] = json!([lines[2].clone(), lines[0].clone()]);
    app.put(url(&draft))
        .acting_as(&editor)
        .json(body)
        .await
        .assert_redirect();
    let left = lines_of(&draft).await?;
    assert_eq!(
        left.iter().map(|line| (line.id, line.position)).collect::<Vec<_>>(),
        vec![(saved[0].id, 0), (saved[2].id, 1)]
    );
    assert!(RequisitionLine::find(saved[1].id).await?.is_none());
    let deleted: Vec<AuditLog> = AuditLog::query()
        .filter(AuditLog::record_type.eq(RequisitionLine::RECORD_TYPE) & AuditLog::record_id.eq(saved[1].id))
        .get()
        .await?;
    assert_eq!(deleted.iter().filter(|entry| entry.event == "deleted").count(), 1);
    assert_eq!(reload(&draft).await.editor_ids.0, vec![buyer.id, editor.id]);

    // Every line removed: an empty draft saves.
    let mut body = saved_form(&draft).await?;
    body["lines"] = json!([]);
    app.put(url(&draft))
        .acting_as(&editor)
        .json(body)
        .await
        .assert_redirect();
    assert!(lines_of(&draft).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_save_takes_200_lines_and_refuses_201(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;

    let mut body = saved_form(&draft).await?;
    let first = body["lines"][0].clone();
    let with = |count: usize| {
        let mut lines = vec![first.clone()];
        lines.extend((1..count).map(|_| line(&bolt, "1")));
        json!(lines)
    };
    body["lines"] = with(201);
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body.clone())
        .await
        .assert_invalid(&["lines"]);
    assert_eq!(lines_of(&draft).await?.len(), 1);

    body["lines"] = with(200);
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(lines_of(&draft).await?.len(), 200);

    Ok(())
}

// --- History --------------------------------------------------------------------------------------

#[laravel::test]
async fn a_save_that_changes_nothing_writes_no_history(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let draft = requisition(
        &s.alpha,
        &buyer,
        vec![req_line(&bolt, "5").from(&acme).with_note("Box")],
    )
    .await?;

    // The page sends quantities with three decimals and notes untrimmed: still no change.
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["quantity"] = json!("5.000");
    body["lines"][0]["note"] = json!("  Box  ");
    body["reason"] = json!("   ");
    let before = audit_count().await?;
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(audit_count().await?, before);
    assert_eq!(reload(&draft).await.editor_ids.0, vec![buyer.id]);

    // A unit change alone logs as one Quantity change ("5 pcs → 5 Box of 100").
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["unit_id"] = json!(box_of_100.id);
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    let line_id = lines_of(&draft).await?[0].id;
    let entries: Vec<AuditLog> = AuditLog::query()
        .filter(AuditLog::record_type.eq(RequisitionLine::RECORD_TYPE) & AuditLog::record_id.eq(line_id))
        .order_by(AuditLog::id)
        .get()
        .await?;
    let last = entries.last().expect("an entry");
    assert_eq!(last.event, "updated");
    let fields: Vec<&str> = last.changes.0.iter().map(|change| change.field.as_str()).collect();
    assert_eq!(fields, ["Quantity"]);
    assert!(
        last.changes.0[0]
            .new
            .as_deref()
            .is_some_and(|new| new.contains("Box of 100")),
        "{:?}",
        last.changes.0
    );

    Ok(())
}

// --- Permissions: one user per case --------------------------------------------------------------

#[laravel::test]
async fn a_fulfiller_without_edit_cannot_save_a_draft(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let fulfiller = member_in(&s.alpha, "Flo Fulfil", "flo@edges.test", &["viewer"]).await?;
    override_access(&s.alpha, &fulfiller, &[(Permission::RequisitionsFulfill, true)]).await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;

    let mut body = saved_form(&draft).await?;
    body["lines"][0]["quantity"] = json!("6");
    app.put(url(&draft))
        .acting_as(&fulfiller)
        .json(body)
        .await
        .assert_forbidden();
    assert_eq!(lines_of(&draft).await?[0].quantity, d("5"));

    Ok(())
}

#[laravel::test]
async fn create_only_may_create_but_not_save_or_reset(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let creator = member_in(&s.alpha, "Cy Creator", "cy@edges.test", &["viewer"]).await?;
    override_access(
        &s.alpha,
        &creator,
        &[
            (Permission::RequisitionsView, true),
            (Permission::RequisitionsCreate, true),
        ],
    )
    .await?;
    let approved = approved_requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;

    app.post("/alpha/requisitions")
        .acting_as(&creator)
        .json(form(vec![line(&bolt, "1")]))
        .await
        .assert_redirect();
    let created = Requisition::query()
        .filter(Requisition::created_by.eq(creator.id))
        .first_or_fail()
        .await?;
    // Their own draft can't be saved without requisitions:edit.
    app.put(url(&created))
        .acting_as(&creator)
        .json(saved_form(&created).await?)
        .await
        .assert_forbidden();
    app.post(format!("{}/draft", url(&approved)))
        .acting_as(&creator)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.post(format!("{}/cancellation", url(&approved)))
        .acting_as(&creator)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert_eq!(reload(&approved).await.state, RequisitionState::Approved);

    Ok(())
}

#[laravel::test]
async fn refusals_come_before_the_form_is_read(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@edges.test", &["viewer"]).await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;
    let junk = json!({ "reason": "x".repeat(600), "lines": "not a list" });

    app.post("/alpha/requisitions")
        .acting_as(&viewer)
        .json(junk.clone())
        .await
        .assert_forbidden();
    app.put(url(&draft))
        .acting_as(&viewer)
        .json(junk.clone())
        .await
        .assert_forbidden();
    app.post(format!("{}/cancellation", url(&draft)))
        .acting_as(&viewer)
        .json(junk)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn guests_are_turned_away(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;

    let status = app.get(url(&draft)).await.status().as_u16();
    assert!(matches!(status, 302 | 303 | 401), "page gave {status}");
    for (path, method) in [
        ("/alpha/requisitions".to_owned(), "post"),
        (url(&draft), "put"),
        (format!("{}/cancellation", url(&draft)), "post"),
        (format!("{}/draft", url(&draft)), "post"),
    ] {
        let request = if method == "put" {
            app.put(&path)
        } else {
            app.post(&path)
        };
        let status = request.json(form(Vec::new())).await.status().as_u16();
        assert!(
            matches!(status, 302 | 303 | 401 | 403 | 419),
            "{method} {path} gave {status}"
        );
    }
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);
    assert_eq!(requisition_count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn a_super_admin_creates_saves_fulfils_cancels_and_resets(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let admin = User::factory().super_admin().create().await?;
    let zenith = supplier(&s.alpha, "Zenith Parts").await?;

    app.get("/alpha/requisitions/create")
        .acting_as(&admin)
        .await
        .assert_ok();
    let mut first = line(&bolt, "1");
    first["supplier_id"] = json!(acme.id);
    app.post("/alpha/requisitions")
        .acting_as(&admin)
        .json(form(vec![first]))
        .await
        .assert_redirect();
    let created = Requisition::query()
        .filter(Requisition::created_by.eq(admin.id))
        .first_or_fail()
        .await?;
    assert_eq!(lines_of(&created).await?[0].supplier_id, Some(acme.id));

    let mut body = saved_form(&created).await?;
    body["lines"][0]["quantity"] = json!("4");
    app.put(url(&created))
        .acting_as(&admin)
        .json(body)
        .await
        .assert_redirect();

    let approved = approved_requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5").from(&acme)]).await?;
    let mut body = saved_form(&approved).await?;
    body["lines"][0]["supplier_id"] = json!(zenith.id);
    app.put(url(&approved))
        .acting_as(&admin)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(lines_of(&approved).await?[0].supplier_id, Some(zenith.id));
    app.post(format!("{}/draft", url(&approved)))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(reload(&approved).await.state, RequisitionState::Draft);
    app.post(format!("{}/cancellation", url(&approved)))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(reload(&approved).await.state, RequisitionState::Cancelled);

    Ok(())
}

// --- States ------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_fulfiller_changes_nothing_but_suppliers_on_an_approved_requisition(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        manager,
        acme,
        bolt,
        nut,
        ..
    } = setup().await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let approved = approved_requisition(
        &s.alpha,
        &buyer,
        vec![req_line(&bolt, "5").from(&acme), req_line(&nut, "2").with_note("Zinc")],
    )
    .await?;
    let body = saved_form(&approved).await?;

    let mut tries: Vec<(&str, Value)> = Vec::new();
    let mut product = body.clone();
    product["lines"][0]["product_id"] = json!(nut.id);
    tries.push(("product", product));
    let mut unit = body.clone();
    unit["lines"][0]["unit_id"] = json!(box_of_100.id);
    tries.push(("unit", unit));
    let mut note = body.clone();
    note["lines"][1]["note"] = json!("Brass");
    tries.push(("note", note));
    let mut removed = body.clone();
    removed["lines"].as_array_mut().expect("lines").pop();
    tries.push(("a removed line", removed));
    let mut reordered = body.clone();
    reordered["lines"].as_array_mut().expect("lines").reverse();
    tries.push(("a reorder", reordered));
    let mut needed_by = body.clone();
    needed_by["needed_by"] = json!("2027-01-15");
    tries.push(("needed by", needed_by));
    let mut new_id = body.clone();
    new_id["lines"][0]["id"] = Value::Null;
    tries.push(("a line sent as new", new_id));

    let before = audit_count().await?;
    for (what, body) in tries {
        let response = app.put(url(&approved)).acting_as(&manager).json(body).await;
        assert_eq!(response.status().as_u16(), 422, "{what}: {}", response.text());
        response.assert_invalid(&["state"]);
    }
    assert_eq!(audit_count().await?, before);
    let lines = lines_of(&approved).await?;
    assert_eq!(
        lines
            .iter()
            .map(|line| (line.product_id, line.quantity.clone(), line.unit_id))
            .collect::<Vec<_>>(),
        vec![
            (bolt.id, d("5"), bolt.purchase_unit_id),
            (nut.id, d("2"), nut.purchase_unit_id)
        ]
    );
    assert_eq!(reload(&approved).await.state, RequisitionState::Approved);

    // Sent unchanged (with three decimals), it saves and stays approved.
    let mut same = body.clone();
    same["lines"][0]["quantity"] = json!("5.000");
    app.put(url(&approved))
        .acting_as(&manager)
        .json(same)
        .await
        .assert_redirect();
    assert_eq!(reload(&approved).await.state, RequisitionState::Approved);

    Ok(())
}

#[laravel::test]
async fn cancel_from_every_state(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        manager,
        bolt,
        ..
    } = setup().await?;

    for state in RequisitionState::ALL {
        let req = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;
        let req = if state == RequisitionState::ToApprove {
            approvals::submit::<Requisition>(&buyer, &s.alpha, req.id, approvals::Request::default()).await?;
            reload(&req).await
        } else if state == RequisitionState::Draft {
            req
        } else {
            set_state(&req, state).await?
        };
        assert_eq!(req.state, state);
        let before = audit_count().await?;
        let response = app
            .post(format!("{}/cancellation", url(&req)))
            .acting_as(&manager)
            .json(json!({ "reason": "No longer needed" }))
            .await;
        let after = reload(&req).await;
        if state.is_final() {
            response.assert_invalid(&["state"]);
            assert_eq!(after.state, state, "{state:?}");
            assert_eq!(after.cancel_reason, None);
            assert_eq!(audit_count().await?, before, "{state:?}: a refused cancel logs nothing");
        } else {
            response.assert_redirect();
            assert_eq!(after.state, RequisitionState::Cancelled, "{state:?}");
            assert_eq!(after.cancel_reason.as_deref(), Some("No longer needed"));
            let entries: Vec<AuditLog> = AuditLog::query()
                .filter(AuditLog::record_type.eq(Requisition::RECORD_TYPE) & AuditLog::record_id.eq(req.id))
                .order_by(AuditLog::id)
                .get()
                .await?;
            assert_eq!(
                entries.last().map(|entry| entry.event.as_str()),
                Some("requisition.cancelled"),
                "{state:?}"
            );
            assert_eq!(
                audit_count().await? - before,
                1,
                "{state:?}: one entry (a withdrawn request joins it)"
            );
        }
    }

    // A cancel reason with a bidi override is refused before anything changes.
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;
    app.post(format!("{}/cancellation", url(&draft)))
        .acting_as(&manager)
        .json(json!({ "reason": "pay \u{202e}me" }))
        .await
        .assert_invalid(&["reason"]);
    assert_eq!(reload(&draft).await.state, RequisitionState::Draft);

    Ok(())
}

#[laravel::test]
async fn back_to_draft_from_every_state(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        manager,
        bolt,
        ..
    } = setup().await?;

    for state in RequisitionState::ALL {
        let req = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "1")]).await?;
        let req = match state {
            RequisitionState::Draft => req,
            RequisitionState::ToApprove => {
                approvals::submit::<Requisition>(&buyer, &s.alpha, req.id, approvals::Request::default()).await?;
                reload(&req).await
            }
            RequisitionState::Approved => {
                approvals::submit::<Requisition>(&buyer, &s.alpha, req.id, approvals::Request::default()).await?;
                let seen = reload(&req).await.approval_id;
                approvals::approve::<Requisition>(&manager, &s.alpha, req.id, seen).await?
            }
            _ => set_state(&req, state).await?,
        };
        assert_eq!(req.state, state);
        let before = audit_count().await?;
        let response = app
            .post(format!("{}/draft", url(&req)))
            .acting_as(&buyer)
            .json(json!({}))
            .await;
        let after = reload(&req).await;
        if state == RequisitionState::Approved {
            response.assert_redirect();
            assert_eq!(after.state, RequisitionState::Draft);
            assert_eq!(after.approval_id, None);
            assert_eq!(after.approved_at, None);
            // The approval stays in the database.
            assert!(
                Approval::query()
                    .filter(Approval::record_id.eq(req.id) & Approval::company_id.eq(s.alpha.id))
                    .exists()
                    .await?
            );
            assert_eq!(audit_count().await? - before, 1);
            // It's a draft again: its lines save.
            let mut body = saved_form(&req).await?;
            body["lines"][0]["quantity"] = json!("3");
            app.put(url(&req)).acting_as(&buyer).json(body).await.assert_redirect();
        } else {
            response.assert_invalid(&["state"]);
            assert_eq!(after.state, state, "{state:?}");
            assert_eq!(after.approval_id, req.approval_id, "{state:?}");
            assert_eq!(audit_count().await?, before, "{state:?}");
        }
    }

    Ok(())
}

// --- Suppliers kept by someone who can't see them --------------------------------------------------

#[laravel::test]
async fn someone_without_suppliers_view_keeps_the_lines_suppliers(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        ivy,
        acme,
        bolt,
        nut,
        ..
    } = setup().await?;
    let zenith = supplier(&s.alpha, "Zenith Parts").await?;
    let draft = requisition(
        &s.alpha,
        &buyer,
        vec![req_line(&bolt, "5").from(&acme), req_line(&nut, "2").from(&zenith)],
    )
    .await?;

    // A tampered page sends null for one supplier and another supplier for the other, and the
    // second line changes product: both lines keep their suppliers.
    let washer = product(&s.alpha, "Washer M8", "WSH-M8").await?;
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["supplier_id"] = Value::Null;
    body["lines"][0]["quantity"] = json!("6");
    body["lines"][1]["supplier_id"] = json!(acme.id);
    body["lines"][1]["product_id"] = json!(washer.id);
    body["lines"][1]["unit_id"] = json!(washer.purchase_unit_id);
    app.put(url(&draft)).acting_as(&ivy).json(body).await.assert_redirect();
    let lines = lines_of(&draft).await?;
    assert_eq!(lines[0].quantity, d("6"));
    assert_eq!(lines[0].supplier_id, Some(acme.id));
    assert_eq!(lines[1].product_id, washer.id);
    assert_eq!(lines[1].supplier_id, Some(zenith.id));

    // An archived supplier on a line stays when the page is saved, by her and by the buyer.
    let mut archived = zenith.clone();
    audit::transaction(async || update!(archived { active: false }).await).await?;
    let mut body = saved_form(&draft).await?;
    body["reason"] = json!("Restock");
    app.put(url(&draft)).acting_as(&ivy).json(body).await.assert_redirect();
    assert_eq!(lines_of(&draft).await?[1].supplier_id, Some(zenith.id));
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["quantity"] = json!("7");
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body.clone())
        .await
        .assert_redirect();
    assert_eq!(lines_of(&draft).await?[1].supplier_id, Some(zenith.id));
    // But a line can't start using it.
    let mut body = saved_form(&draft).await?;
    body["lines"][0]["supplier_id"] = json!(zenith.id);
    app.put(url(&draft))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.0.supplier_id"]);

    // Creating: a supplier she sends is ignored.
    let mut sent = line(&bolt, "1");
    sent["supplier_id"] = json!(acme.id);
    app.post("/alpha/requisitions")
        .acting_as(&ivy)
        .json(form(vec![sent]))
        .await
        .assert_redirect();
    let hers = Requisition::query()
        .filter(Requisition::created_by.eq(ivy.id))
        .first_or_fail()
        .await?;
    assert_eq!(lines_of(&hers).await?[0].supplier_id, None);

    // Her create page has no supplier anywhere in its props.
    let page = app.get("/alpha/requisitions/create").acting_as(&ivy).await;
    page.assert_ok().assert_inertia();
    let page = app.get(url(&draft)).acting_as(&ivy).await;
    let text = page.text();
    assert!(!text.contains("Acme Supply") && !text.contains("Zenith Parts"));

    Ok(())
}

// --- Stale and concurrent saves -----------------------------------------------------------------------

#[laravel::test]
async fn two_saves_from_the_same_page_at_once_save_only_one(app: Application) -> laravel::Result<()> {
    let Setup { s, buyer, bolt, .. } = setup().await?;
    let draft = requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5")]).await?;
    let opened = saved_form(&draft).await?;

    let save = |quantity: &'static str| {
        let (app, buyer, url, mut body) = (app.clone(), buyer.clone(), url(&draft), opened.clone());
        body["lines"][0]["quantity"] = json!(quantity);
        task::spawn(async move {
            let response = app.put(url).acting_as(&buyer).json(body).await;
            response.status().as_u16()
        })
    };
    let first = save("6");
    let second = save("7");
    let mut statuses = vec![
        first.await.expect("the first save"),
        second.await.expect("the second save"),
    ];
    statuses.sort_unstable();
    assert_eq!(
        statuses.iter().filter(|status| **status == 422).count(),
        1,
        "{statuses:?}"
    );
    assert!(matches!(statuses[0], 302 | 303), "{statuses:?}");
    let quantity = lines_of(&draft).await?[0].quantity.clone();
    assert!(quantity == d("6") || quantity == d("7"));

    Ok(())
}

#[laravel::test]
async fn a_stale_page_can_not_change_an_approved_requisitions_suppliers(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        manager,
        acme,
        bolt,
        ..
    } = setup().await?;
    let zenith = supplier(&s.alpha, "Zenith Parts").await?;
    let approved = approved_requisition(&s.alpha, &buyer, vec![req_line(&bolt, "5").from(&acme)]).await?;
    let opened = saved_form(&approved).await?;

    // Someone sets it back to draft and approves it again in between.
    app.travel(1.seconds());
    let mut moved = reload(&approved).await;
    audit::transaction(async || {
        update!(moved {
            updated_at: laravel::now().timestamp()
        })
        .await
    })
    .await?;

    let mut stale = opened;
    stale["lines"][0]["supplier_id"] = json!(zenith.id);
    app.put(url(&approved))
        .acting_as(&manager)
        .json(stale)
        .await
        .assert_invalid(&["state"]);
    assert_eq!(lines_of(&approved).await?[0].supplier_id, Some(acme.id));

    // A save with no lines at all is refused, not read as "remove every line".
    let mut no_lines = saved_form(&approved).await?;
    no_lines.as_object_mut().expect("a form").remove("lines");
    app.put(url(&approved))
        .acting_as(&manager)
        .json(no_lines)
        .await
        .assert_invalid(&["state"]);
    assert_eq!(lines_of(&approved).await?.len(), 1);

    Ok(())
}

// --- Wrong input ---------------------------------------------------------------------------------------

#[laravel::test]
async fn wrong_quantities_dates_and_lengths_are_refused(app: Application) -> laravel::Result<()> {
    let Setup { buyer, bolt, .. } = setup().await?;
    let bad = |quantity: Value| {
        let mut bad = line(&bolt, "1");
        bad["quantity"] = quantity;
        bad
    };
    let mut long_note = line(&bolt, "1");
    long_note["note"] = json!("n".repeat(201));
    let mut nul_note = line(&bolt, "1");
    nul_note["note"] = json!("a\u{0}b");

    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(json!({
            "needed_by": "2026-02-30",
            "reason": "r".repeat(501),
            "lines": [
                bad(json!("-1")),
                bad(json!("abc")),
                bad(json!("100000000000")),
                bad(json!("1e3")),
                long_note,
                nul_note,
            ],
        }))
        .await
        .assert_invalid(&[
            "needed_by",
            "reason",
            "lines.0.quantity",
            "lines.1.quantity",
            "lines.2.quantity",
            "lines.3.quantity",
            "lines.4.note",
        ]);
    assert_eq!(requisition_count().await?, 0);

    // A product id that is text is refused.
    let mut product_text = line(&bolt, "1");
    product_text["product_id"] = json!("bolt");
    let response = app
        .post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(form(vec![product_text]))
        .await;
    assert_eq!(response.status().as_u16(), 422, "{}", response.text());
    assert_eq!(requisition_count().await?, 0);

    // A NUL inside a note is refused by the line check.
    let mut nul_note = line(&bolt, "1");
    nul_note["note"] = json!("a\u{0}b");
    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(form(vec![nul_note]))
        .await
        .assert_invalid(&["lines.0.note"]);

    // A reason with a bidi override is refused; 500 characters and the largest quantity pass.
    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(json!({ "needed_by": null, "reason": "a\u{202e}b", "lines": [] }))
        .await
        .assert_invalid(&["reason"]);
    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .json(json!({
            "needed_by": "2026-12-31",
            "reason": "r".repeat(500),
            "lines": [bad(json!("99999999999")), bad(json!("0.001"))],
        }))
        .await
        .assert_redirect();
    let saved = Requisition::query().first_or_fail().await?;
    let lines = lines_of(&saved).await?;
    assert_eq!(lines[0].quantity, d("99999999999"));
    assert_eq!(lines[1].quantity, d("0.001"));

    Ok(())
}

#[laravel::test]
async fn creating_flashes_the_toast_and_opens_the_page(app: Application) -> laravel::Result<()> {
    let Setup { buyer, bolt, .. } = setup().await?;

    app.post("/alpha/requisitions")
        .acting_as(&buyer)
        .from("/alpha/requisitions/create")
        .json(form(vec![line(&bolt, "1")]))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .component("requisitions/Form")
        .equals("requisition.number", "REQ2600001")
        .flash("toast", "Requisition REQ2600001 created.");

    Ok(())
}
