//! Sprint 14 slice 5, the purchase order page: create (numbers, fill-in, expected date), save
//! (lines, money, locks by state), Cancel, the live totals and the line defaults, with company
//! isolation, permissions and history.

use crate::support::{
    TwoCompanies, assert_cannot_reach, member_in, page_history, po_line, product, purchase_order, set_po_state,
    supplier, supplier_price, two_companies,
};
use app::audit;
use app::models::{
    CompanyPartner, CompanyProduct, Group, GroupPermission, GroupUser, Partner, PoState, Product, ProductType,
    PurchaseOrder, PurchaseOrderLine, SupplierPrice, Unit, User,
};
use laravel::model::{create, joined, update};
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// Alpha and Beta, a buyer in each (Purchase: User), Acme Supply (a supplier owned by Alpha),
/// a Hex bolt M8 counted in pcs and a "Box of 100" unit.
struct Setup {
    s: TwoCompanies,
    buyer: User,
    beta_buyer: User,
    acme: Partner,
    bolt: Product,
    box_of_100: Unit,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let buyer = member_in(&s.alpha, "Bo Buyer", "bo@buyer.test", &["purchase_user"]).await?;
    let beta_buyer = member_in(&s.beta, "Ben Buyer", "ben@buyer.test", &["purchase_user"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    Ok(Setup {
        s,
        buyer,
        beta_buyer,
        acme,
        bolt,
        box_of_100,
    })
}

fn line(product: &Product, quantity: &str, unit_price: &str) -> Value {
    json!({
        "id": null,
        "product_id": product.id,
        "description": product.name,
        "quantity": quantity,
        "unit_id": product.purchase_unit_id,
        "unit_price": unit_price,
    })
}

fn form(supplier: &Partner, lines: Vec<Value>) -> Value {
    json!({ "supplier_id": supplier.id, "expected_date": null, "notes": null, "lines": lines })
}

/// The form of a saved PO as its page sends it, every line with its id.
async fn saved_form(order: &PurchaseOrder) -> laravel::Result<Value> {
    let lines: Vec<Value> = lines_of(order)
        .await?
        .into_iter()
        .map(|line| {
            json!({
                "id": line.id,
                "product_id": line.product_id,
                "description": line.description,
                "quantity": line.quantity.to_string(),
                "unit_id": line.unit_id,
                "unit_price": line.unit_price.to_string(),
            })
        })
        .collect();
    let order = PurchaseOrder::find_or_fail(order.id).await?;
    Ok(json!({
        "supplier_id": order.supplier_id,
        "expected_date": order.expected_date.map(|date| date.to_string()),
        "notes": order.notes,
        "lines": lines,
    }))
}

async fn lines_of(order: &PurchaseOrder) -> laravel::Result<Vec<PurchaseOrderLine>> {
    PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(order.id))
        .order_by(PurchaseOrderLine::position)
        .get()
        .await
}

async fn latest(company_id: i64) -> laravel::Result<PurchaseOrder> {
    PurchaseOrder::query()
        .filter(PurchaseOrder::company_id.eq(company_id))
        .order_by(PurchaseOrder::id.desc())
        .first_or_fail()
        .await
}

fn first_error(response: &TestResponse, field: &str) -> String {
    response.json()["errors"][field][0]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// A group in `company` with exactly these permissions, and `user` in it.
async fn custom_group(company_id: i64, permissions: &[&str], user: &User) -> laravel::Result<()> {
    let group = create!(Group {
        company_id: company_id,
        name: "Custom",
        level: 0,
    })
    .await?;
    for permission in permissions {
        create!(GroupPermission {
            group_id: group.id,
            permission: *permission,
        })
        .await?;
    }
    group
        .users()
        .attach((user, joined!(GroupUser { company_id: company_id })))
        .await
}

fn mid_december(app: &Application) {
    app.travel_to("2026-12-11T02:00:00Z".parse::<Timestamp>().expect("a time"));
}

// --- Creating -----------------------------------------------------------------------------

#[laravel::test]
async fn the_first_po_of_alpha_and_of_beta_is_po2600001(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        beta_buyer,
        acme,
        bolt,
        ..
    } = setup().await?;
    mid_december(&app);

    let response = app
        .post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "5", "250")]))
        .await;
    let alpha_po = latest(s.alpha.id).await?;
    response.assert_redirect_to(format!("/alpha/purchase-orders/{}", alpha_po.id));
    assert_eq!(alpha_po.number, "PO2600001");
    assert_eq!(alpha_po.state, PoState::Draft);
    assert_eq!(alpha_po.created_by, Some(buyer.id));
    assert_eq!(alpha_po.total, d("1250.00"));
    assert_eq!(alpha_po.untaxed_total, d("1250.00"));

    app.post("/beta/purchase-orders")
        .acting_as(&beta_buyer)
        .json(form(&acme, vec![line(&bolt, "1", "1")]))
        .await
        .assert_redirect();
    assert_eq!(latest(s.beta.id).await?.number, "PO2600001");

    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, Vec::new()))
        .await
        .assert_redirect();
    assert_eq!(latest(s.alpha.id).await?.number, "PO2600002");

    Ok(())
}

#[laravel::test]
async fn a_number_already_taken_is_explained_not_a_500(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    mid_december(&app);
    audit::transaction(async || {
        create!(PurchaseOrder {
            company_id: s.alpha.id,
            number: "PO2600001",
            supplier_id: acme.id,
        })
        .await
    })
    .await?;

    let response = app
        .post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1", "1")]))
        .await;
    response.assert_invalid(&["number"]);
    assert_eq!(
        first_error(&response, "number"),
        "PO2600001 was just taken by another purchase order. Save again."
    );
    assert_eq!(PurchaseOrder::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn the_server_copies_unit_factor_and_category_and_ignores_client_totals(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        acme,
        bolt,
        box_of_100,
        ..
    } = setup().await?;
    let mut first = line(&bolt, "3", "0.3333");
    first["line_total"] = json!("999.00");
    let mut boxes = line(&bolt, "1", "0.335");
    boxes["unit_id"] = json!(box_of_100.id);
    let mut body = form(&acme, vec![first, boxes, line(&bolt, "1", "0.335")]);
    body["total"] = json!("1.00");
    body["untaxed_total"] = json!("1.00");

    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    let lines = lines_of(&order).await?;
    let totals: Vec<String> = lines.iter().map(|line| line.line_total.to_string()).collect();
    assert_eq!(totals, ["1.00", "0.34", "0.34"]);
    assert_eq!(order.total.to_string(), "1.68");
    assert_eq!(lines[1].unit_factor, d("100"));
    assert_eq!(lines[1].unit_category_id, bolt.unit_category_id);
    assert_eq!(lines[0].unit_factor, d("1"));

    // The preview is the same calculation.
    let preview = app
        .post("/alpha/purchase-orders/totals")
        .acting_as(&buyer)
        .json(json!({ "lines": [
            { "quantity": "3", "unit_price": "0.3333" },
            { "quantity": "1", "unit_price": "0.335" },
            { "quantity": "1", "unit_price": "0.335" },
        ] }))
        .await
        .assert_ok()
        .json();
    assert_eq!(preview["lines"], json!(["1.00", "0.34", "0.34"]));
    assert_eq!(preview["total"], json!(order.total.to_string()));
    assert_eq!(preview["untaxedTotal"], json!("1.68"));

    // A half typed line has no total and leaves the others counted.
    let preview = app
        .post("/alpha/purchase-orders/totals")
        .acting_as(&buyer)
        .json(json!({ "lines": [
            { "quantity": "2", "unit_price": "1.5" },
            { "quantity": "", "unit_price": "4" },
            { "quantity": "1", "unit_price": "0.12345" },
        ] }))
        .await
        .assert_ok()
        .json();
    assert_eq!(preview["lines"], json!(["3.00", null, null]));
    assert_eq!(preview["total"], json!("3.00"));

    Ok(())
}

#[laravel::test]
async fn the_unit_factor_is_copied_again_on_every_save(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        acme,
        bolt,
        box_of_100,
        ..
    } = setup().await?;
    let order = purchase_order(
        &s.alpha,
        &acme,
        &buyer,
        vec![po_line(&bolt, "2", "10").in_unit(box_of_100.id)],
    )
    .await?;
    let mut unit = box_of_100.clone();
    audit::transaction(async || update!(unit { factor: d("120") }).await).await?;

    app.put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .json(saved_form(&order).await?)
        .await
        .assert_redirect();
    assert_eq!(lines_of(&order).await?[0].unit_factor, d("120"));

    Ok(())
}

#[laravel::test]
async fn too_large_amounts_are_refused_with_field_errors(app: Application) -> laravel::Result<()> {
    let Setup { buyer, acme, bolt, .. } = setup().await?;

    let response = app
        .post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "99999999999", "9999999999")]))
        .await;
    response.assert_invalid(&["lines.0.unit_price"]);

    // Lines that each fit but together don't.
    let big = line(&bolt, "100000", "9000000");
    let response = app
        .post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![big.clone(), big.clone()]))
        .await;
    response.assert_invalid(&["state"]);

    let preview = app
        .post("/alpha/purchase-orders/totals")
        .acting_as(&buyer)
        .json(json!({ "lines": [
            { "quantity": "99999999999", "unit_price": "9999999999" },
        ] }))
        .await
        .assert_ok()
        .json();
    assert_eq!(preview["lines"], json!([null]));
    assert_eq!(preview["total"], Value::Null);

    for bad in [
        line(&bolt, "0", "1"),
        line(&bolt, "1.2345", "1"),
        line(&bolt, "1", "1.23456"),
        line(&bolt, "1", "-1"),
    ] {
        let response = app
            .post("/alpha/purchase-orders")
            .acting_as(&buyer)
            .json(form(&acme, vec![bad]))
            .await;
        assert_eq!(response.status().as_u16(), 422);
    }
    let mut kilos = line(&bolt, "1", "1");
    kilos["unit_id"] = json!(Unit::KG);
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![kilos]))
        .await
        .assert_invalid(&["lines.0.unit_id"]);
    assert_eq!(PurchaseOrder::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn at_most_200_lines(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;

    let lines: Vec<Value> = (0..201).map(|_| line(&bolt, "1", "1")).collect();
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, lines))
        .await
        .assert_invalid(&["lines"]);

    let lines: Vec<Value> = (0..200).map(|_| line(&bolt, "1", "1")).collect();
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, lines))
        .await
        .assert_redirect();
    assert_eq!(lines_of(&latest(s.alpha.id).await?).await?.len(), 200);

    Ok(())
}

// --- Fill-in and the expected date ---------------------------------------------------------

#[laravel::test]
async fn a_new_line_fills_in_from_the_supplier_price(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        beta_buyer,
        acme,
        bolt,
        box_of_100,
        ..
    } = setup().await?;
    let mut price = supplier_price(&s.alpha, &acme, &bolt, "250", "PHP").await?;
    audit::transaction(async || {
        update!(price {
            unit_id: box_of_100.id,
            supplier_code: Some("AC-M8"),
            min_quantity: Some(d("100")),
            lead_time_days: Some(7),
        })
        .await
    })
    .await?;
    let url = format!(
        "/alpha/purchase-orders/line-defaults?supplier_id={}&product_id={}",
        acme.id, bolt.id
    );

    let defaults = app.get(&url).acting_as(&buyer).await.assert_ok().json();
    assert_eq!(defaults["unitId"], json!(box_of_100.id));
    assert_eq!(defaults["supplierCode"], "AC-M8");
    assert_eq!(defaults["unitPrice"], "250.0000");
    assert_eq!(defaults["minQuantity"], "100.000");
    assert_eq!(defaults["leadTimeDays"], 7);
    assert_eq!(defaults["description"], "Hex bolt M8");
    assert_eq!(defaults["unitCategoryId"], json!(bolt.unit_category_id));

    // Beta uses the price Alpha added.
    let beta = app
        .get(url.replace("/alpha/", "/beta/"))
        .acting_as(&beta_buyer)
        .await
        .assert_ok()
        .json();
    assert_eq!(beta["unitPrice"], "250.0000");

    // A saved line takes the code.
    let mut boxed = line(&bolt, "5", "250");
    boxed["unit_id"] = json!(box_of_100.id);
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![boxed]))
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    assert_eq!(lines_of(&order).await?[0].supplier_code.as_deref(), Some("AC-M8"));

    Ok(())
}

#[laravel::test]
async fn a_usd_price_fills_a_php_company_unit_and_code_only(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        acme,
        bolt,
        box_of_100,
        ..
    } = setup().await?;
    let mut price = supplier_price(&s.alpha, &acme, &bolt, "4.5", "USD").await?;
    audit::transaction(async || {
        update!(price {
            unit_id: box_of_100.id,
            supplier_code: Some("AC-M8"),
        })
        .await
    })
    .await?;

    let defaults = app
        .get(format!(
            "/alpha/purchase-orders/line-defaults?supplier_id={}&product_id={}",
            acme.id, bolt.id
        ))
        .acting_as(&buyer)
        .await
        .assert_ok()
        .json();
    assert_eq!(defaults["unitId"], json!(box_of_100.id));
    assert_eq!(defaults["supplierCode"], "AC-M8");
    assert_eq!(defaults["unitPrice"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn line_defaults_need_a_po_writer_and_hide_prices_without_suppliers_view(
    app: Application,
) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    supplier_price(&s.alpha, &acme, &bolt, "250", "PHP").await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    let writer = create!(User::factory() { name: "Wes Writer", email: "wes@writer.test" }).await?;
    crate::support::join(&s.alpha, &writer).await?;
    custom_group(s.alpha.id, &["purchase-orders:view", "purchase-orders:create"], &writer).await?;
    let url = format!(
        "/alpha/purchase-orders/line-defaults?supplier_id={}&product_id={}",
        acme.id, bolt.id
    );

    app.get(&url).acting_as(&viewer).await.assert_forbidden();
    let defaults = app.get(&url).acting_as(&writer).await.assert_ok().json();
    assert_eq!(defaults["unitId"], json!(bolt.purchase_unit_id));
    assert_eq!(defaults["unitPrice"], Value::Null);
    assert_eq!(defaults["supplierCode"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_expected_date_is_today_in_manila_plus_the_longest_lead_time(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    for (product, days) in [(&bolt, 3), (&nut, 7)] {
        let mut price = supplier_price(&s.alpha, &acme, product, "1", "PHP").await?;
        audit::transaction(async || {
            update!(price {
                lead_time_days: Some(days)
            })
            .await
        })
        .await?;
    }
    // 20:00 UTC on New Year's Eve is already 1 January in Manila.
    app.travel_to("2026-12-31T20:00:00Z".parse::<Timestamp>().expect("a time"));

    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1", "1"), line(&nut, "1", "1")]))
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    assert_eq!(
        order.expected_date.map(|date| date.to_string()).as_deref(),
        Some("2027-01-08")
    );
    assert_eq!(order.number, "PO2700001");

    // A date given stays; no lead time leaves it empty.
    let mut given = form(&acme, vec![line(&bolt, "1", "1")]);
    given["expected_date"] = json!("2027-02-01");
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(given)
        .await
        .assert_redirect();
    assert_eq!(
        latest(s.alpha.id)
            .await?
            .expected_date
            .map(|date| date.to_string())
            .as_deref(),
        Some("2027-02-01")
    );
    let other = product(&s.alpha, "Washer", "WASH").await?;
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&other, "1", "1")]))
        .await
        .assert_redirect();
    assert_eq!(latest(s.alpha.id).await?.expected_date, None);

    Ok(())
}

// --- Pickers: archived and hidden ----------------------------------------------------------

#[laravel::test]
async fn archived_or_hidden_suppliers_and_products_are_refused_on_new_pos_but_kept(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let customer = crate::support::customer(&s.alpha, "Cora Customer").await?;

    let mut archived = acme.clone();
    audit::transaction(async || update!(archived { active: false }).await).await?;
    let mut gone = bolt.clone();
    audit::transaction(async || update!(gone { active: false }).await).await?;

    let refused = app
        .post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, Vec::new()))
        .await;
    refused.assert_invalid(&["supplier_id"]);
    assert_eq!(first_error(&refused, "supplier_id"), "Acme Supply is archived.");
    // A contact that isn't a supplier gets the plain message, never its name.
    let not_a_supplier = app
        .post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&customer, Vec::new()))
        .await;
    not_a_supplier.assert_invalid(&["supplier_id"]);
    assert_eq!(first_error(&not_a_supplier, "supplier_id"), "Pick a supplier.");

    let fresh = supplier(&s.alpha, "Bolt Depot").await?;
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&fresh, vec![line(&bolt, "1", "1")]))
        .await
        .assert_invalid(&["lines.0.product_id"]);

    // The existing PO keeps both, and its line may change quantity.
    let mut body = saved_form(&order).await?;
    body["lines"][0]["quantity"] = json!("4");
    body["notes"] = json!("Call before delivery");
    app.put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .json(body.clone())
        .await
        .assert_redirect();
    assert_eq!(lines_of(&order).await?[0].quantity, d("4"));
    // A second line of the archived product is new: refused.
    body["lines"].as_array_mut().expect("lines").push(line(&bolt, "1", "1"));
    app.put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.1.product_id"]);

    // Hidden here works the same.
    let hidden_supplier = supplier(&s.alpha, "Quiet Supply").await?;
    audit::transaction(async || {
        create!(CompanyPartner {
            company_id: s.alpha.id,
            partner_id: hidden_supplier.id,
            active: false,
        })
        .await
    })
    .await?;
    let washer = product(&s.alpha, "Washer", "WASH").await?;
    audit::transaction(async || {
        create!(CompanyProduct {
            company_id: s.alpha.id,
            product_id: washer.id,
            unit_category_id: washer.unit_category_id,
            active: false,
        })
        .await
    })
    .await?;
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&hidden_supplier, Vec::new()))
        .await
        .assert_invalid(&["supplier_id"]);
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&fresh, vec![line(&washer, "1", "1")]))
        .await
        .assert_invalid(&["lines.0.product_id"]);

    Ok(())
}

#[laravel::test]
async fn a_line_id_from_another_po_is_refused(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let mine = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let other = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "9", "9")]).await?;
    let other_line = lines_of(&other).await?.remove(0);

    let mut body = saved_form(&mine).await?;
    body["lines"][0]["id"] = json!(other_line.id);
    app.put(format!("/alpha/purchase-orders/{}", mine.id))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.0.id"]);
    let other_line = PurchaseOrderLine::find_or_fail(other_line.id).await?;
    assert_eq!(other_line.purchase_order_id, other.id);
    assert_eq!(other_line.quantity, d("9"));

    Ok(())
}

// --- States ---------------------------------------------------------------------------------

#[laravel::test]
async fn an_approved_po_locks_supplier_and_lines_but_not_date_and_notes(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let body = saved_form(&order).await?;
    let order = set_po_state(&order, PoState::Approved).await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);

    let mut changed = body.clone();
    changed["lines"][0]["quantity"] = json!("2");
    app.put(&url)
        .acting_as(&buyer)
        .json(changed)
        .await
        .assert_invalid(&["state"]);
    let other = supplier(&s.alpha, "Bolt Depot").await?;
    app.put(&url)
        .acting_as(&buyer)
        .json(json!({ "supplier_id": other.id, "expected_date": null, "notes": null }))
        .await
        .assert_invalid(&["state"]);

    app.put(&url)
        .acting_as(&buyer)
        .json(json!({ "expected_date": "2027-03-01", "notes": "Gate 2" }))
        .await
        .assert_redirect();
    let order = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(order.notes.as_deref(), Some("Gate 2"));
    assert_eq!(
        order.expected_date.map(|date| date.to_string()).as_deref(),
        Some("2027-03-01")
    );
    assert_eq!(order.state, PoState::Approved);
    assert_eq!(lines_of(&order).await?[0].quantity, d("1"));

    // Waiting for approval is read-only.
    let waiting = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let waiting = set_po_state(&waiting, PoState::ToApprove).await?;
    app.put(format!("/alpha/purchase-orders/{}", waiting.id))
        .acting_as(&buyer)
        .json(json!({ "notes": "x" }))
        .await
        .assert_invalid(&["state"]);

    Ok(())
}

#[laravel::test]
async fn cancel_is_final(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let manager = member_in(&s.alpha, "Max Manager", "max@manager.test", &["purchase_manager"]).await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let body = saved_form(&order).await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);

    app.post(format!("{url}/cancellation"))
        .acting_as(&buyer)
        .json(json!({ "reason": null }))
        .await
        .assert_forbidden();
    app.post(format!("{url}/cancellation"))
        .acting_as(&manager)
        .json(json!({ "reason": "  Ordered twice  " }))
        .await
        .assert_redirect();
    let cancelled = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(cancelled.state, PoState::Cancelled);
    assert_eq!(cancelled.cancel_reason.as_deref(), Some("Ordered twice"));
    assert_eq!(cancelled.cancelled_by, Some(manager.id));
    assert!(cancelled.cancelled_at.is_some());

    app.post(format!("{url}/cancellation"))
        .acting_as(&manager)
        .json(json!({ "reason": null }))
        .await
        .assert_invalid(&["state"]);
    app.put(&url)
        .acting_as(&manager)
        .json(body)
        .await
        .assert_invalid(&["state"]);
    app.put(&url)
        .acting_as(&manager)
        .json(json!({ "notes": "late" }))
        .await
        .assert_invalid(&["state"]);
    assert_eq!(PurchaseOrder::find_or_fail(order.id).await?.notes, None);

    // An approved one may be cancelled while nothing is received, and so may one waiting for
    // approval (its request is withdrawn: `po_approvals`).
    let approved = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let approved = set_po_state(&approved, PoState::Approved).await?;
    app.post(format!("/alpha/purchase-orders/{}/cancellation", approved.id))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_redirect();
    let waiting = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let waiting = set_po_state(&waiting, PoState::ToApprove).await?;
    app.post(format!("/alpha/purchase-orders/{}/cancellation", waiting.id))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(PurchaseOrder::find_or_fail(waiting.id).await?.state, PoState::Cancelled);

    // There is no delete.
    let status = app.delete(&url).acting_as(&manager).await.status().as_u16();
    assert!(status == 404 || status == 405, "delete answered {status}");
    assert!(PurchaseOrder::find(order.id).await?.is_some());

    Ok(())
}

// --- Isolation and permissions --------------------------------------------------------------

#[laravel::test]
async fn another_companys_po_is_out_of_reach(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        beta_buyer,
        acme,
        bolt,
        ..
    } = setup().await?;
    let beta_po = purchase_order(&s.beta, &acme, &beta_buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let beta_url = format!("/beta/purchase-orders/{}", beta_po.id);

    assert_cannot_reach(&app, &buyer, &beta_url).await;
    assert_cannot_reach(&app, &buyer, "/beta/purchase-orders/create").await;
    app.put(&beta_url)
        .acting_as(&buyer)
        .json(saved_form(&beta_po).await?)
        .await
        .assert_forbidden();
    app.post("/beta/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, Vec::new()))
        .await
        .assert_forbidden();
    app.post(format!("{beta_url}/cancellation"))
        .acting_as(&buyer)
        .json(json!({}))
        .await
        .assert_forbidden();

    // Beta's PO through Alpha's URL isn't found.
    let through_alpha = format!("/alpha/purchase-orders/{}", beta_po.id);
    app.get(&through_alpha).acting_as(&buyer).await.assert_not_found();
    let status = app
        .put(&through_alpha)
        .acting_as(&buyer)
        .json(saved_form(&beta_po).await?)
        .await
        .status()
        .as_u16();
    assert_eq!(status, 404);
    assert_eq!(PurchaseOrder::find_or_fail(beta_po.id).await?.total, beta_po.total);

    Ok(())
}

#[laravel::test]
async fn each_action_needs_its_permission(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    let seller = member_in(&s.alpha, "Sid Sales", "sid@sales.test", &["sales_own"]).await?;

    // No `purchase-orders:view`.
    app.get(&url).acting_as(&seller).await.assert_forbidden();
    // View only.
    app.get(&url)
        .acting_as(&viewer)
        .await
        .assert_ok()
        .assert_inertia()
        .component("purchase-orders/Form")
        .equals("order.number", order.number.clone())
        .equals("can.edit", false)
        .equals("can.cancel", false);
    app.get("/alpha/purchase-orders/create")
        .acting_as(&viewer)
        .await
        .assert_forbidden();
    app.post("/alpha/purchase-orders")
        .acting_as(&viewer)
        .json(form(&acme, Vec::new()))
        .await
        .assert_forbidden();
    app.put(&url)
        .acting_as(&viewer)
        .json(saved_form(&order).await?)
        .await
        .assert_forbidden();
    app.post(format!("{url}/cancellation"))
        .acting_as(&viewer)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.post("/alpha/purchase-orders/totals")
        .acting_as(&viewer)
        .json(json!({ "lines": [] }))
        .await
        .assert_forbidden();

    // Create without edit: may create, not save an existing one.
    let creator = create!(User::factory() { name: "Cy Creator", email: "cy@creator.test" }).await?;
    crate::support::join(&s.alpha, &creator).await?;
    custom_group(
        s.alpha.id,
        &["purchase-orders:view", "purchase-orders:create", "products:view"],
        &creator,
    )
    .await?;
    app.post("/alpha/purchase-orders")
        .acting_as(&creator)
        .json(form(&acme, Vec::new()))
        .await
        .assert_redirect();
    app.put(&url)
        .acting_as(&creator)
        .json(saved_form(&order).await?)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn the_page_shows_the_po_with_its_lines(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        acme,
        bolt,
        box_of_100,
        ..
    } = setup().await?;
    let order = purchase_order(
        &s.alpha,
        &acme,
        &buyer,
        vec![po_line(&bolt, "5", "250").in_unit(box_of_100.id)],
    )
    .await?;

    app.get(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .await
        .assert_ok()
        .assert_inertia()
        .component("purchase-orders/Form")
        .equals("order.supplier.label", "Acme Supply")
        .equals("order.state", "draft")
        .equals("order.total", "1250.00")
        .equals("order.createdBy", "Bo Buyer")
        .equals("order.lines.0.product.label", "[BOLT-M8] Hex bolt M8")
        .equals("order.lines.0.quantity", "5.000")
        .equals("order.lines.0.unitPrice", "250.0000")
        .equals("order.lines.0.lineTotal", "1250.00")
        .equals("order.lines.0.unitId", box_of_100.id)
        .equals("can.edit", true)
        .equals("can.cancel", false);

    app.get("/alpha/purchase-orders/create")
        .acting_as(&buyer)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("order", Value::Null);

    Ok(())
}

#[laravel::test]
async fn a_line_sent_without_a_description_takes_the_product_name(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let washer = product(&s.alpha, "Washer", "WASH").await?;
    let mut body = form(&acme, vec![line(&bolt, "1", "1"), line(&washer, "1", "1")]);
    body["lines"][0].as_object_mut().expect("a line").remove("description");
    body["lines"][1]["description"] = json!("   ");
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    let lines = lines_of(&order).await?;
    assert_eq!(lines[0].description, "Hex bolt M8");
    assert_eq!(lines[1].description, "Washer");

    // A saved line keeps its own description when none is sent; one given another product takes
    // that product's name.
    let mut edited = PurchaseOrderLine::find_or_fail(lines[0].id).await?;
    audit::transaction(async || {
        update!(edited {
            description: "Bolts, galvanised"
        })
        .await
    })
    .await?;
    let mut body = saved_form(&order).await?;
    for line in body["lines"].as_array_mut().expect("lines") {
        line.as_object_mut().expect("a line").remove("description");
    }
    body["lines"][1]["product_id"] = json!(bolt.id);
    app.put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    let lines = lines_of(&order).await?;
    assert_eq!(lines[0].description, "Bolts, galvanised");
    assert_eq!(lines[1].description, "Hex bolt M8");

    Ok(())
}

// --- History and the product guard ----------------------------------------------------------

#[laravel::test]
async fn each_step_and_line_change_shows_in_the_po_history(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let manager = member_in(&s.alpha, "Max Manager", "max@manager.test", &["purchase_manager"]).await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "5", "250"), line(&nut, "1", "1")]))
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);

    // Change the bolt's quantity, drop the nut, add a washer.
    let washer = product(&s.alpha, "Washer", "WASH").await?;
    let mut body = saved_form(&order).await?;
    body["lines"][0]["quantity"] = json!("6");
    body["lines"].as_array_mut().expect("lines").remove(1);
    body["lines"]
        .as_array_mut()
        .expect("lines")
        .push(line(&washer, "2", "3"));
    app.put(&url).acting_as(&buyer).json(body).await.assert_redirect();
    let lines = lines_of(&order).await?;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1].description, "Washer");
    assert_eq!(lines[1].position, 1);
    assert_eq!(PurchaseOrder::find_or_fail(order.id).await?.total, d("1506.00"));

    app.post(format!("{url}/cancellation"))
        .acting_as(&manager)
        .json(json!({ "reason": "Ordered twice" }))
        .await
        .assert_redirect();

    let history = page_history(&app, &manager, url).await;
    let events: Vec<(String, String)> = history
        .iter()
        .map(|entry| {
            (
                entry["recordType"].as_str().unwrap_or_default().to_owned(),
                entry["event"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    for expected in [
        ("purchase_order", "created"),
        ("purchase_order", "po.cancelled"),
        ("purchase_order_line", "created"),
        ("purchase_order_line", "updated"),
        ("purchase_order_line", "deleted"),
    ] {
        assert!(
            events.iter().any(|(t, e)| t == expected.0 && e == expected.1),
            "missing {expected:?} in {events:?}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_product_on_a_saved_line_keeps_its_type(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1", "1")]))
        .await
        .assert_redirect();
    let manager = crate::support::manager_of(&s.alpha, "Ivy Inventory", "ivy@inventory.test").await?;

    let response = app
        .put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&manager)
        .json(crate::support::edit_form(
            &bolt,
            json!({ "product_type": ProductType::Service }),
        ))
        .await;
    response.assert_invalid(&["product_type"]);
    assert!(SupplierPrice::query().count().await? == 0);

    Ok(())
}
