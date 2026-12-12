//! Sprint 15 slice 3, edges of the Receive page and the receipt page: super admins and deny
//! overrides, odd quantities and wrong types, errors on the page's rows with empty rows between,
//! refused characters, no history or number on a failed receive, the toasts, a lowered tolerance,
//! and no prices anywhere in the props.

use crate::support::{
    TwoCompanies, approved_po, entries, location, main_location, main_warehouse, member_in, po_line, po_lines, product,
    purchase_order, receive_po, set_po_state, supplier, two_companies,
};
use app::access::Permission;
use app::audit::{self, FieldChange};
use app::models::{
    Company, Partner, PermissionOverride, PoState, Product, PurchaseOrder, Receipt, StockMove, Unit, User,
};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

struct Setup {
    s: TwoCompanies,
    receiver: User,
    acme: Partner,
    bolt: Product,
    washer: Product,
    box_of_100: Unit,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    audit::act_as(&s.alpha_user);
    let receiver = member_in(&s.alpha, "Rae Receiver", "rae@edges.test", &["inventory_user"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    Ok(Setup {
        s,
        receiver,
        acme,
        bolt,
        washer,
        box_of_100,
    })
}

/// An approved Alpha PO: 10 bolts at 37.4567, 5 Box of 100 at 281.1234 and 7 washers at 3.3333
/// (odd prices, so any leak shows in the props).
async fn order(w: &Setup) -> laravel::Result<PurchaseOrder> {
    approved_po(
        &w.s.alpha,
        &w.acme,
        &w.s.alpha_user,
        vec![
            po_line(&w.bolt, "10", "37.4567"),
            po_line(&w.bolt, "5", "281.1234").in_unit(w.box_of_100.id),
            po_line(&w.washer, "7", "3.3333"),
        ],
    )
    .await
}

/// The form with these raw JSON quantities, one per PO line in page order, each line with its
/// received quantity as a page opened now shows it.
async fn form(company: &Company, order: &PurchaseOrder, quantities: &[Value]) -> Value {
    let lines: Vec<Value> = po_lines(order)
        .await
        .expect("lines")
        .iter()
        .zip(quantities)
        .map(|(line, quantity)| json!({ "id": line.id, "quantity": quantity, "received": line.received_quantity }))
        .collect();
    let stock = main_location(company).await.expect("the main location");
    json!({ "location_id": stock.id, "supplier_reference": null, "notes": null, "lines": lines })
}

fn receive_url(order: &PurchaseOrder) -> String {
    format!("/alpha/purchase-orders/{}/receipts", order.id)
}

fn page_url(order: &PurchaseOrder) -> String {
    format!("{}/create", receive_url(order))
}

fn first_error(response: &laravel::testing::TestResponse, field: &str) -> String {
    response.json()["errors"][field][0]
        .as_str()
        .unwrap_or_default()
        .to_owned()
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

async fn set_tolerance(company: &Company, tolerance: &str) -> laravel::Result<()> {
    // Fresh, so setting it back to the first value still counts as a change.
    let mut company = Company::find_or_fail(company.id).await?;
    let tolerance = d(tolerance);
    audit::transaction(async || {
        update!(company {
            receipt_tolerance: tolerance.clone()
        })
        .await?;
        Ok(())
    })
    .await
}

async fn received_entries(order: &PurchaseOrder) -> laravel::Result<Vec<app::models::AuditLog>> {
    Ok(entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await?
        .into_iter()
        .filter(|entry| entry.event == "po.received")
        .collect())
}

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old: old.map(str::to_owned),
        new: new.map(str::to_owned),
    }
}

// ---------------------------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_super_admin_receives_without_being_a_member(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let admin = create!(User::factory() { name: "Su Per", email: "super@receipts.test", is_super_admin: true }).await?;

    app.get(page_url(&order)).acting_as(&admin).await.assert_ok();
    let body = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
    app.post(receive_url(&order))
        .acting_as(&admin)
        .json(body)
        .await
        .assert_redirect();
    let receipt = Receipt::query().first_or_fail().await?;
    assert_eq!(receipt.received_by, Some(admin.id));

    let response = app
        .get(format!("/alpha/receipts/{}", receipt.id))
        .acting_as(&admin)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("receipt.receivedBy"), Some(&json!("Su Per")));
    assert_eq!(received_entries(&order).await?[0].user_id, Some(admin.id));
    Ok(())
}

#[laravel::test]
async fn a_deny_override_on_receive_or_view_refuses_receiving(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let receipt = receive_po(&w.s.alpha, &order, &["1"]).await?;
    let no_receive = member_in(&w.s.alpha, "No Receive", "noreceive@edges.test", &["inventory_user"]).await?;
    deny(&w.s.alpha, &no_receive, Permission::PurchaseOrdersReceive).await?;
    let no_view = member_in(&w.s.alpha, "No View", "noview@edges.test", &["inventory_user"]).await?;
    deny(&w.s.alpha, &no_view, Permission::PurchaseOrdersView).await?;

    for user in [&no_receive, &no_view] {
        app.get(page_url(&order)).acting_as(user).await.assert_forbidden();
        let body = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
        app.post(receive_url(&order))
            .acting_as(user)
            .json(body)
            .await
            .assert_forbidden();
    }
    // Without receive the receipt still opens; without view it doesn't.
    app.get(format!("/alpha/receipts/{}", receipt.id))
        .acting_as(&no_receive)
        .await
        .assert_ok();
    app.get(format!("/alpha/receipts/{}", receipt.id))
        .acting_as(&no_view)
        .await
        .assert_forbidden();
    assert_eq!(Receipt::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn a_guest_is_refused(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let body = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
    let status = app.post(receive_url(&order)).json(body).await.status().as_u16();
    assert!(status == 401 || status == 302, "{status}");
    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Quantities and wrong types
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn odd_quantities_are_refused_on_their_row(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    for bad in [
        json!("-1"),
        json!("1.2345"),
        json!("abc"),
        json!("1e3"),
        json!("1,000"),
        json!("999999999999"),
        json!("99999999999.999"),
        json!(-1),
        json!(true),
        json!(["1"]),
    ] {
        let body = form(&w.s.alpha, &order, &[Value::Null, bad.clone(), Value::Null]).await;
        let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
        assert_eq!(response.status().as_u16(), 422, "{bad}: {}", response.text());
        let errors = response.json()["errors"].clone();
        assert!(errors.get("lines.1.quantity").is_some(), "{bad}: {errors}");
        assert!(errors.get("lines.0.quantity").is_none(), "{bad}: {errors}");
    }
    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn empty_and_zero_quantities_count_as_nothing(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    for quantities in [
        [json!(""), json!("0"), Value::Null],
        [json!("0.000"), json!(0), json!("  ")],
    ] {
        let body = form(&w.s.alpha, &order, &quantities).await;
        let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
        response.assert_invalid(&["lines"]);
        assert_eq!(
            first_error(&response, "lines"),
            "Enter a quantity on at least one line."
        );
    }
    // No `lines` at all: refused (the stale-page check sees none of the PO's lines).
    let mut body = form(&w.s.alpha, &order, &[]).await;
    body.as_object_mut().expect("a form").remove("lines");
    let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
    assert_eq!(response.status().as_u16(), 422, "{}", response.text());
    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_json_number_quantity_is_received_exactly(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let body = form(&w.s.alpha, &order, &[json!(2.5), Value::Null, json!("1.001")]).await;
    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_redirect();
    let received: Vec<Decimal> = po_lines(&order)
        .await?
        .into_iter()
        .map(|line| line.received_quantity)
        .collect();
    assert_eq!(received, vec![d("2.5"), d("0"), d("1.001")]);
    Ok(())
}

#[laravel::test]
async fn wrong_types_are_field_errors_not_server_errors(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let base = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
    let cases: Vec<(Value, &str)> = vec![
        (
            {
                let mut b = base.clone();
                b["location_id"] = json!("abc");
                b
            },
            "location_id",
        ),
        (
            {
                let mut b = base.clone();
                b["location_id"] = Value::Null;
                b
            },
            "location_id",
        ),
        (
            {
                let mut b = base.clone();
                b.as_object_mut().unwrap().remove("location_id");
                b
            },
            "location_id",
        ),
        (
            {
                let mut b = base.clone();
                b["location_id"] = json!(999_999_999);
                b
            },
            "location_id",
        ),
        (
            {
                let mut b = base.clone();
                b["lines"] = json!("all");
                b
            },
            "lines",
        ),
        (
            {
                let mut b = base.clone();
                b["lines"][0] = json!({ "quantity": "1" });
                b
            },
            "lines.0.id",
        ),
        (
            {
                let mut b = base.clone();
                b["lines"][0]["id"] = json!("x");
                b
            },
            "lines.0.id",
        ),
        (
            {
                let mut b = base.clone();
                b["supplier_reference"] = json!(42);
                b
            },
            "supplier_reference",
        ),
        (
            {
                let mut b = base.clone();
                b["notes"] = json!({ "a": 1 });
                b
            },
            "notes",
        ),
    ];
    for (body, field) in cases {
        let response = app
            .post(receive_url(&order))
            .acting_as(&w.receiver)
            .json(body.clone())
            .await;
        assert_eq!(response.status().as_u16(), 422, "{body}: {}", response.text());
        assert!(
            response.json()["errors"].get(field).is_some(),
            "{field} for {body}: {}",
            response.text()
        );
    }
    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn more_than_200_lines_are_refused(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let line = po_lines(&order).await?[0].id;
    let lines: Vec<Value> = (0..201)
        .map(|_| json!({ "id": line, "quantity": null, "received": "0" }))
        .collect();
    let stock = main_location(&w.s.alpha).await?;
    let body = json!({ "location_id": stock.id, "lines": lines });
    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_invalid(&["lines"]);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Errors on the page's rows
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn errors_land_on_their_rows_with_empty_rows_between(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;

    // Over the cap on rows 0 and 2, row 1 left empty.
    let body = form(&w.s.alpha, &order, &[json!("11"), Value::Null, json!("8")]).await;
    let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
    response.assert_invalid(&["lines.0.quantity", "lines.2.quantity"]);
    let errors = response.json()["errors"].clone();
    assert!(errors.get("lines.1.quantity").is_none(), "{errors}");
    assert_eq!(
        first_error(&response, "lines.0.quantity"),
        "At most 10 pcs can be received (10 pcs ordered)."
    );
    assert_eq!(
        first_error(&response, "lines.2.quantity"),
        "At most 7 pcs can be received (7 pcs ordered)."
    );

    // A rule error on the last row, behind two empty rows.
    let body = form(&w.s.alpha, &order, &[Value::Null, json!(""), json!("1.0001")]).await;
    let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
    response.assert_invalid(&["lines.2.quantity"]);
    assert!(response.json()["errors"].get("lines.0.quantity").is_none());

    // The same line again as a fourth row: that row says so.
    let mut body = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
    let again = body["lines"][0].clone();
    body["lines"].as_array_mut().expect("lines").push(again);
    let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
    response.assert_invalid(&["lines.3.quantity"]);
    assert_eq!(first_error(&response, "lines.3.quantity"), "This line is listed twice.");

    // A line of another Alpha PO.
    let other = approved_po(&w.s.alpha, &w.acme, &w.s.alpha_user, vec![po_line(&w.bolt, "3", "1")]).await?;
    let mut body = form(&w.s.alpha, &order, &[Value::Null, Value::Null, Value::Null]).await;
    let foreign = json!({ "id": po_lines(&other).await?[0].id, "quantity": "1", "received": "0" });
    body["lines"].as_array_mut().expect("lines").push(foreign);
    let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
    response.assert_invalid(&["lines.3.quantity"]);
    assert_eq!(
        first_error(&response, "lines.3.quantity"),
        format!("This line isn't on {}.", order.number)
    );

    assert_eq!(Receipt::query().count().await?, 0);
    assert!(received_entries(&order).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn an_archived_location_is_refused(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let warehouse = main_warehouse(&w.s.alpha).await?;
    let mut shelf = location(&w.s.alpha, &warehouse, "Old shelf").await?;
    audit::transaction(async || {
        update!(shelf { active: false }).await?;
        Ok(())
    })
    .await?;
    let mut body = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
    body["location_id"] = json!(shelf.id);
    let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
    response.assert_invalid(&["location_id"]);
    assert_eq!(first_error(&response, "location_id"), "WH/Old shelf is archived.");
    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Reference and notes
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn refused_characters_in_the_reference_or_notes(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    for (field, text) in [
        ("supplier_reference", "DR\u{0}1042"),
        ("supplier_reference", "DR\u{202E}1042"),
        ("notes", "Two \u{0} dented"),
        ("notes", "Two \u{2066}boxes\u{2069} dented"),
    ] {
        let mut body = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
        body[field] = json!(text);
        app.post(receive_url(&order))
            .acting_as(&w.receiver)
            .json(body)
            .await
            .assert_invalid(&[field]);
    }
    assert_eq!(Receipt::query().count().await?, 0);

    // Blank ones are kept as nothing; multibyte text counts characters, not bytes.
    let mut body = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
    body["supplier_reference"] = json!("   ");
    body["notes"] = json!("é".repeat(5000));
    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_redirect();
    let receipt = Receipt::query().first_or_fail().await?;
    assert_eq!(receipt.supplier_reference, None);
    assert_eq!(receipt.notes.map(|notes| notes.chars().count()), Some(5000));

    let mut body = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
    body["supplier_reference"] = json!("ñ".repeat(64));
    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_redirect();
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History, numbers and toasts
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_failed_receive_writes_nothing_and_takes_no_number(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let moves_before = StockMove::query().count().await?;

    let body = form(&w.s.alpha, &order, &[json!("6"), json!("6"), Value::Null]).await;
    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_invalid(&["lines.1.quantity"]);
    assert!(received_entries(&order).await?.is_empty());
    assert_eq!(StockMove::query().count().await?, moves_before);
    assert!(
        po_lines(&order)
            .await?
            .iter()
            .all(|line| line.received_quantity.is_zero())
    );

    let mut body = form(&w.s.alpha, &order, &[json!("6"), json!("2"), Value::Null]).await;
    body["supplier_reference"] = json!("DR-1042");
    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_redirect();
    let receipt = Receipt::query().first_or_fail().await?;
    assert_eq!(receipt.number, "RCPT2600001");

    let written = received_entries(&order).await?;
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].user_id, Some(w.receiver.id));
    assert_eq!(
        written[0].changes.0,
        vec![
            change("State", Some("Approved"), Some("Partially received")),
            change("Receipt", None, Some("RCPT2600001")),
            change("Location", None, Some("WH/Stock")),
            change("Reference", None, Some("DR-1042")),
            change(
                "Lines received",
                None,
                Some("Hex bolt M8: 6 pcs; Hex bolt M8: 2 Box of 100")
            ),
        ]
    );
    // Nothing about prices or costs in the entry.
    let text = serde_json::to_string(&written[0].changes.0)?;
    assert!(!text.contains("37.4567") && !text.contains("281.1234"), "{text}");
    Ok(())
}

#[laravel::test]
async fn the_receive_toast_names_the_receipt_and_the_po(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let lines = po_lines(&order).await?;
    let stock = main_location(&w.s.alpha).await?;
    let location_id = stock.id.to_string();
    let first_id = lines[0].id.to_string();
    let second_id = lines[1].id.to_string();
    let third_id = lines[2].id.to_string();
    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .from(&page_url(&order))
        .follow_redirects()
        .form([
            ("location_id", location_id.as_str()),
            ("lines[0][id]", first_id.as_str()),
            ("lines[0][quantity]", "2"),
            ("lines[0][received]", "0.000"),
            ("lines[1][id]", second_id.as_str()),
            ("lines[1][quantity]", ""),
            ("lines[1][received]", "0.000"),
            ("lines[2][id]", third_id.as_str()),
            ("lines[2][quantity]", ""),
            ("lines[2][received]", "0.000"),
        ])
        .await
        .assert_ok()
        .assert_inertia()
        .component("receipts/Show")
        .flash("toast", format!("Receipt RCPT2600001 saved for {}.", order.number));
    Ok(())
}

#[laravel::test]
async fn a_po_that_cant_be_received_goes_back_with_the_reason(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let received = order(&w).await?;
    receive_po(&w.s.alpha, &received, &["10", "5", "7"]).await?;
    let waiting = set_po_state(
        &purchase_order(&w.s.alpha, &w.acme, &w.s.alpha_user, vec![po_line(&w.bolt, "1", "1")]).await?,
        PoState::ToApprove,
    )
    .await?;
    let cancelled = set_po_state(
        &purchase_order(&w.s.alpha, &w.acme, &w.s.alpha_user, vec![po_line(&w.bolt, "1", "1")]).await?,
        PoState::Cancelled,
    )
    .await?;
    let draft = purchase_order(&w.s.alpha, &w.acme, &w.s.alpha_user, vec![po_line(&w.bolt, "1", "1")]).await?;

    for (order, reason) in [
        (&received, format!("{} is already received.", received.number)),
        (&waiting, format!("{} is waiting for approval.", waiting.number)),
        (
            &cancelled,
            format!("{} is cancelled, so it can't be received.", cancelled.number),
        ),
        (&draft, format!("{} is draft, so it can't be received.", draft.number)),
    ] {
        app.get(page_url(order))
            .acting_as(&w.receiver)
            .follow_redirects()
            .await
            .assert_ok()
            .assert_inertia()
            .component("purchase-orders/Form")
            .flash("error", reason);
    }
    Ok(())
}

#[laravel::test]
async fn unknown_ids_are_not_found(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    for url in [
        "/alpha/purchase-orders/999999999/receipts/create".to_owned(),
        "/alpha/receipts/999999999".to_owned(),
        "/alpha/receipts/abc".to_owned(),
        "/alpha/purchase-orders/abc/receipts/create".to_owned(),
    ] {
        let status = app.get(&url).acting_as(&w.receiver).await.status().as_u16();
        assert!(status == 404, "{url}: {status}");
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Tolerance and props
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_lowered_tolerance_leaves_nothing_more_to_take(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    set_tolerance(&w.s.alpha, "2").await?;
    let order = order(&w).await?;
    receive_po(&w.s.alpha, &order, &["10.2"]).await?;
    set_tolerance(&w.s.alpha, "0").await?;

    let response = app.get(page_url(&order)).acting_as(&w.receiver).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("order.lines.0.received"), Some(&json!("10.200")));
    assert_eq!(page.prop("order.lines.0.remaining"), Some(&json!("0.000")));
    assert_eq!(page.prop("order.lines.0.maximum"), Some(&json!("10.000")));
    assert_eq!(page.prop("order.lines.0.receivable"), Some(&json!("0.000")));

    let body = form(&w.s.alpha, &order, &[json!("0.001"), Value::Null, Value::Null]).await;
    let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
    response.assert_invalid(&["lines.0.quantity"]);
    assert_eq!(
        first_error(&response, "lines.0.quantity"),
        "At most 10 pcs can be received (10 pcs ordered); 10.2 pcs already received."
    );
    Ok(())
}

#[laravel::test]
async fn no_prices_or_costs_anywhere_in_the_props(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let response = app.get(page_url(&order)).acting_as(&w.receiver).await;
    let page = response.assert_ok().assert_inertia();
    let order_props = page.prop("order").expect("order").to_string();
    let locations = page.prop("locations").expect("locations").to_string();
    for text in [&order_props, &locations] {
        for word in [
            "price", "Price", "cost", "Cost", "total", "Total", "37.4567", "281.1234", "3.3333", "374.57",
        ] {
            assert!(!text.contains(word), "{word} in {text}");
        }
    }

    let receipt = receive_po(&w.s.alpha, &order, &["10", "5", "7"]).await?;
    let response = app
        .get(format!("/alpha/receipts/{}", receipt.id))
        .acting_as(&w.receiver)
        .await;
    let page = response.assert_ok().assert_inertia();
    let receipt_props = page.prop("receipt").expect("receipt").to_string();
    // The deferred arrows hold ids and a count only.
    let deferred = page.load_deferred_props().await;
    let neighbours = deferred.prop("neighbours").cloned().unwrap_or(Value::Null).to_string();
    for word in ["price", "Price", "cost", "Cost", "37.4567", "281.1234"] {
        assert!(!neighbours.contains(word), "{word} in {neighbours}");
    }
    for word in [
        "price", "Price", "cost", "Cost", "total", "Total", "37.4567", "281.1234", "3.3333", "2.8112",
    ] {
        assert!(!receipt_props.contains(word), "{word} in {receipt_props}");
    }
    Ok(())
}

#[laravel::test]
async fn receipt_lines_keep_the_page_order_of_the_po(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    // The lines sent last-first: the receipt still lists them as the PO does.
    let mut body = form(&w.s.alpha, &order, &[json!("1"), json!("1"), json!("1")]).await;
    let reversed: Vec<Value> = body["lines"].as_array().expect("lines").iter().rev().cloned().collect();
    body["lines"] = json!(reversed);
    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_redirect();
    let receipt = Receipt::query().first_or_fail().await?;
    let response = app
        .get(format!("/alpha/receipts/{}", receipt.id))
        .acting_as(&w.receiver)
        .await;
    let page = response.assert_ok().assert_inertia();
    let products: Vec<String> = page
        .prop("receipt.lines")
        .and_then(Value::as_array)
        .expect("lines")
        .iter()
        .map(|line| {
            format!(
                "{} {}",
                line["product"].as_str().unwrap_or_default(),
                line["unitName"].as_str().unwrap_or_default()
            )
        })
        .collect();
    assert_eq!(
        products,
        vec![
            "[BOLT-M8] Hex bolt M8 pcs",
            "[BOLT-M8] Hex bolt M8 Box of 100",
            "[WASH-M8] Washer M8 pcs"
        ]
    );
    Ok(())
}

#[laravel::test]
async fn beta_location_in_alpha_and_alpha_line_in_beta_are_refused(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let beta_order = approved_po(&w.s.beta, &w.acme, &w.s.beta_user, vec![po_line(&w.bolt, "3", "1")]).await?;
    let beta_receiver = member_in(&w.s.beta, "Bo Receiver", "bo@edges.test", &["inventory_user"]).await?;

    // Alpha's PO line through Beta's PO.
    let mut body = form(&w.s.beta, &beta_order, &[Value::Null]).await;
    let foreign = json!({ "id": po_lines(&order).await?[0].id, "quantity": "1", "received": "0" });
    body["lines"].as_array_mut().expect("lines").push(foreign);
    app.post(format!("/beta/purchase-orders/{}/receipts", beta_order.id))
        .acting_as(&beta_receiver)
        .json(body)
        .await
        .assert_invalid(&["lines.1.quantity"]);

    // Alpha's location on Beta's PO.
    let mut body = form(&w.s.beta, &beta_order, &[json!("1")]).await;
    body["location_id"] = json!(main_location(&w.s.alpha).await?.id);
    app.post(format!("/beta/purchase-orders/{}/receipts", beta_order.id))
        .acting_as(&beta_receiver)
        .json(body)
        .await
        .assert_invalid(&["location_id"]);

    // Beta's page lists only Beta's locations.
    let response = app
        .get(format!("/beta/purchase-orders/{}/receipts/create", beta_order.id))
        .acting_as(&beta_receiver)
        .await;
    let page = response.assert_ok().assert_inertia();
    let alpha_stock = main_location(&w.s.alpha).await?.id;
    let ids: Vec<i64> = page
        .prop("locations")
        .and_then(Value::as_array)
        .expect("locations")
        .iter()
        .filter_map(|location| location["id"].as_i64())
        .collect();
    assert!(!ids.contains(&alpha_stock), "{ids:?}");
    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn loosely_written_quantities_are_read_exactly(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let body = form(&w.s.alpha, &order, &[json!(".5"), json!("1."), json!("+2")]).await;
    let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
    let status = response.status().as_u16();
    assert!(
        status == 302 || status == 303 || status == 422,
        "{status}: {}",
        response.text()
    );
    if status == 422 {
        return Ok(());
    }
    let received: Vec<Decimal> = po_lines(&order)
        .await?
        .into_iter()
        .map(|line| line.received_quantity)
        .collect();
    assert_eq!(received, vec![d("0.5"), d("1"), d("2")]);
    Ok(())
}

#[laravel::test]
async fn a_tampered_or_missing_received_is_refused_as_a_stale_page(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    receive_po(&w.s.alpha, &order, &["4"]).await?;

    // A received figure that doesn't match, or a wrong-typed one: nothing received. (A row left
    // out isn't compared: only the rows sent are.)
    let mut lowered = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
    lowered["lines"][0]["received"] = json!("0");
    for body in [lowered] {
        let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
        response.assert_invalid(&["state"]);
        assert_eq!(
            first_error(&response, "state"),
            format!(
                "Someone received against {} since you opened this page. Reload to see it.",
                order.number
            )
        );
    }
    for bad in [json!("abc"), json!("-1"), Value::Null, json!("4.0001")] {
        let mut body = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
        body["lines"][0]["received"] = bad.clone();
        let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
        assert_eq!(response.status().as_u16(), 422, "{bad}: {}", response.text());
    }
    // The same figure written with another scale is the same.
    let mut body = form(&w.s.alpha, &order, &[json!("1"), Value::Null, Value::Null]).await;
    body["lines"][0]["received"] = json!("4");
    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(po_lines(&order).await?[0].received_quantity, d("5"));
    Ok(())
}

#[laravel::test]
async fn the_same_page_posted_twice_receives_once(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    // The page as opened; the browser's Back restores it and Receive is pressed again.
    let body = form(&w.s.alpha, &order, &[json!("6"), Value::Null, Value::Null]).await;
    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .json(body.clone())
        .await
        .assert_redirect();
    let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
    response.assert_invalid(&["state"]);
    assert_eq!(
        first_error(&response, "state"),
        format!(
            "Someone received against {} since you opened this page. Reload to see it.",
            order.number
        )
    );
    assert_eq!(Receipt::query().count().await?, 1);
    assert_eq!(po_lines(&order).await?[0].received_quantity, d("6"));
    assert_eq!(received_entries(&order).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn two_tabs_the_second_is_refused_until_reloaded(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    let other = member_in(&w.s.alpha, "Tab Two", "tab2@edges.test", &["inventory_user"]).await?;
    // Both tabs opened before either received; each takes a different line.
    let first_tab = form(&w.s.alpha, &order, &[json!("6"), Value::Null, Value::Null]).await;
    let second_tab = form(&w.s.alpha, &order, &[Value::Null, Value::Null, json!("7")]).await;

    app.post(receive_url(&order))
        .acting_as(&w.receiver)
        .json(first_tab)
        .await
        .assert_redirect();
    app.post(receive_url(&order))
        .acting_as(&other)
        .json(second_tab)
        .await
        .assert_invalid(&["state"]);
    assert_eq!(Receipt::query().count().await?, 1);

    // Reloaded, the second tab's page sends what is received now and goes through.
    let response = app.get(page_url(&order)).acting_as(&other).await;
    let page = response.assert_ok().assert_inertia();
    let lines: Vec<Value> = page
        .prop("order.lines")
        .and_then(Value::as_array)
        .expect("lines")
        .iter()
        .zip([Value::Null, Value::Null, json!("7")])
        .map(|(line, quantity)| json!({ "id": line["id"], "quantity": quantity, "received": line["received"] }))
        .collect();
    let stock = main_location(&w.s.alpha).await?;
    app.post(receive_url(&order))
        .acting_as(&other)
        .json(json!({ "location_id": stock.id, "lines": lines }))
        .await
        .assert_redirect();
    assert_eq!(Receipt::query().count().await?, 2);
    Ok(())
}

#[laravel::test]
async fn the_receive_post_is_throttled(app: Application) -> laravel::Result<()> {
    let w = setup().await?;
    let order = order(&w).await?;
    app.freeze_time();
    let mut statuses = Vec::new();
    for _ in 0..31 {
        // Nothing typed: refused, but each post still counts.
        let body = form(&w.s.alpha, &order, &[Value::Null, Value::Null, Value::Null]).await;
        let response = app.post(receive_url(&order)).acting_as(&w.receiver).json(body).await;
        statuses.push(response.status().as_u16());
    }
    assert!(statuses[..30].iter().all(|status| *status == 422), "{statuses:?}");
    assert_eq!(statuses[30], 429, "{statuses:?}");
    Ok(())
}
