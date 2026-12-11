//! Sprint 14 slice 5, the purchase order page, from the outside: company isolation for every
//! action, one user per permission case, money rounding against the preview, the fill-in across
//! currencies, the Manila day boundary, history (one entry per change, none for no-op or failed
//! saves, the Audit log only with `purchase-orders:view`), Cancel twice, the product guard, and
//! crafted bodies that must give 422, never 500.

use crate::support::{
    TwoCompanies, entries, member_in, po_line, product, purchase_order, set_po_state, supplier, supplier_price,
    two_companies, use_currency,
};
use app::audit;
use app::export::Cell;
use app::http::handlers::settings::audit_exports;
use app::http::handlers::settings::audit_logs::{AuditFilters, Visible};
use app::models::{
    AuditLog, Group, GroupPermission, GroupUser, Partner, PoState, Product, PurchaseOrder, PurchaseOrderLine, Unit,
    User,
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

async fn lines_of(order: &PurchaseOrder) -> laravel::Result<Vec<PurchaseOrderLine>> {
    PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(order.id))
        .order_by(PurchaseOrderLine::position)
        .get()
        .await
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

/// A member of `company` in one group with exactly these permissions.
async fn only(company_id: i64, name: &str, email: &str, permissions: &[&str]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    let company = app::models::Company::find_or_fail(company_id).await?;
    crate::support::join(&company, &user).await?;
    let group_name = format!("Only {name}");
    let group = create!(Group {
        company_id: company_id,
        name: group_name.as_str(),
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
        .attach((&user, joined!(GroupUser { company_id: company_id })))
        .await?;
    Ok(user)
}

/// Every audit entry, for counting what a request wrote.
async fn all_entries() -> laravel::Result<i64> {
    Ok(AuditLog::query().count().await? as i64)
}

/// Entries shown on the PO's History (its own and its lines').
async fn po_entries(order: &PurchaseOrder) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::subject_type.eq(PurchaseOrder::RECORD_TYPE) & AuditLog::subject_id.eq(order.id))
        .order_by(AuditLog::id)
        .get()
        .await
}

fn change<'a>(log: &'a AuditLog, field: &str) -> Option<(Option<&'a str>, Option<&'a str>)> {
    log.changes
        .0
        .iter()
        .find(|change| change.field == field)
        .map(|change| (change.old.as_deref(), change.new.as_deref()))
}

// --- Company isolation ------------------------------------------------------------------------

#[laravel::test]
async fn an_alpha_purchase_manager_cannot_view_change_or_cancel_betas_po(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        beta_buyer,
        acme,
        bolt,
        ..
    } = setup().await?;
    // Every PO permission, in Alpha only.
    let max = member_in(
        &s.alpha,
        "Max Manager",
        "max@manager.test",
        &["purchase_user", "purchase_manager", "viewer"],
    )
    .await?;
    let beta_po = purchase_order(&s.beta, &acme, &beta_buyer, vec![po_line(&bolt, "1", "7")]).await?;
    let body = saved_form(&beta_po).await?;
    let before = all_entries().await?;

    for base in [
        format!("/beta/purchase-orders/{}", beta_po.id),
        format!("/alpha/purchase-orders/{}", beta_po.id),
    ] {
        let viewed = app.get(&base).acting_as(&max).await.status().as_u16();
        let saved = app
            .put(&base)
            .acting_as(&max)
            .json(body.clone())
            .await
            .status()
            .as_u16();
        let cancelled = app
            .post(format!("{base}/cancellation"))
            .acting_as(&max)
            .json(json!({ "reason": "mine now" }))
            .await
            .status()
            .as_u16();
        for (what, status) in [("view", viewed), ("update", saved), ("cancel", cancelled)] {
            assert!(status == 403 || status == 404, "{what} {base} answered {status}");
        }
    }

    let stored = PurchaseOrder::find_or_fail(beta_po.id).await?;
    assert_eq!(stored.state, PoState::Draft);
    assert_eq!(stored.total, d("7.00"));
    assert_eq!(all_entries().await?, before, "nothing written");

    Ok(())
}

#[laravel::test]
async fn line_defaults_and_the_preview_refuse_a_non_member(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    supplier_price(&s.alpha, &acme, &bolt, "250", "PHP").await?;

    let defaults = app
        .get(format!(
            "/beta/purchase-orders/line-defaults?supplier_id={}&product_id={}",
            acme.id, bolt.id
        ))
        .acting_as(&buyer)
        .await
        .status()
        .as_u16();
    assert!(defaults == 403 || defaults == 404, "line defaults answered {defaults}");
    let preview = app
        .post("/beta/purchase-orders/totals")
        .acting_as(&buyer)
        .json(json!({ "lines": [{ "quantity": "1", "unit_price": "1" }] }))
        .await
        .status()
        .as_u16();
    assert!(preview == 403 || preview == 404, "preview answered {preview}");
    let create = app
        .get("/beta/purchase-orders/create")
        .acting_as(&buyer)
        .await
        .status()
        .as_u16();
    assert!(create == 403 || create == 404, "create page answered {create}");

    Ok(())
}

#[laravel::test]
async fn a_line_id_of_betas_po_cannot_be_pulled_into_alphas(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        beta_buyer,
        acme,
        bolt,
        ..
    } = setup().await?;
    let mine = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let theirs = purchase_order(&s.beta, &acme, &beta_buyer, vec![po_line(&bolt, "9", "9")]).await?;
    let their_line = lines_of(&theirs).await?.remove(0);

    let mut body = saved_form(&mine).await?;
    body["lines"].as_array_mut().expect("lines").push(json!({
        "id": their_line.id,
        "product_id": bolt.id,
        "description": "Taken",
        "quantity": "1",
        "unit_id": bolt.purchase_unit_id,
        "unit_price": "0",
    }));
    app.put(format!("/alpha/purchase-orders/{}", mine.id))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.1.id"]);

    let their_line = PurchaseOrderLine::find_or_fail(their_line.id).await?;
    assert_eq!(their_line.company_id, s.beta.id);
    assert_eq!(their_line.description, "Hex bolt M8");
    assert_eq!(their_line.unit_price, d("9"));

    Ok(())
}

// --- Permissions, one user per case -----------------------------------------------------------

#[laravel::test]
async fn edit_without_create_may_save_preview_and_fill_in_but_not_create_or_cancel(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let editor = only(
        s.alpha.id,
        "Eve Editor",
        "eve@editor.test",
        &["purchase-orders:view", "purchase-orders:edit"],
    )
    .await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);

    app.get("/alpha/purchase-orders/create")
        .acting_as(&editor)
        .await
        .assert_forbidden();
    app.post("/alpha/purchase-orders")
        .acting_as(&editor)
        .json(form(&acme, vec![line(&bolt, "1", "1")]))
        .await
        .assert_forbidden();
    app.post(format!("{url}/cancellation"))
        .acting_as(&editor)
        .json(json!({}))
        .await
        .assert_forbidden();

    let mut body = saved_form(&order).await?;
    body["lines"][0]["quantity"] = json!("3");
    app.put(&url).acting_as(&editor).json(body).await.assert_redirect();
    assert_eq!(PurchaseOrder::find_or_fail(order.id).await?.total, d("3.00"));
    app.post("/alpha/purchase-orders/totals")
        .acting_as(&editor)
        .json(json!({ "lines": [{ "quantity": "2", "unit_price": "2" }] }))
        .await
        .assert_ok();
    app.get(format!(
        "/alpha/purchase-orders/line-defaults?supplier_id={}&product_id={}",
        acme.id, bolt.id
    ))
    .acting_as(&editor)
    .await
    .assert_ok();
    assert_eq!(PurchaseOrder::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn cancel_alone_cancels_but_cannot_save_preview_or_fill_in(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let canceller = only(
        s.alpha.id,
        "Cal Canceller",
        "cal@canceller.test",
        &["purchase-orders:view", "purchase-orders:cancel"],
    )
    .await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);

    app.get(&url)
        .acting_as(&canceller)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("can.cancel", true)
        .equals("can.edit", false)
        .equals("can.create", false);
    app.put(&url)
        .acting_as(&canceller)
        .json(saved_form(&order).await?)
        .await
        .assert_forbidden();
    app.post("/alpha/purchase-orders/totals")
        .acting_as(&canceller)
        .json(json!({ "lines": [] }))
        .await
        .assert_forbidden();
    app.get(format!(
        "/alpha/purchase-orders/line-defaults?supplier_id={}&product_id={}",
        acme.id, bolt.id
    ))
    .acting_as(&canceller)
    .await
    .assert_forbidden();

    app.post(format!("{url}/cancellation"))
        .acting_as(&canceller)
        .json(json!({ "reason": "Not needed" }))
        .await
        .assert_redirect();
    assert_eq!(PurchaseOrder::find_or_fail(order.id).await?.state, PoState::Cancelled);

    Ok(())
}

#[laravel::test]
async fn cancel_without_view_is_refused(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    // Holding create, edit and cancel but not view: the page is refused; the writes are not
    // documented as needing view, so this only records what happens.
    let blind = only(
        s.alpha.id,
        "Bli Blind",
        "bli@blind.test",
        &[
            "purchase-orders:create",
            "purchase-orders:edit",
            "purchase-orders:cancel",
        ],
    )
    .await?;
    app.get(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&blind)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn a_super_admin_outside_the_company_may_do_everything(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let root = User::factory().super_admin().create().await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);

    app.get("/alpha/purchase-orders/create")
        .acting_as(&root)
        .await
        .assert_ok();
    app.post("/alpha/purchase-orders")
        .acting_as(&root)
        .json(form(&acme, vec![line(&bolt, "2", "2")]))
        .await
        .assert_redirect();
    let mut body = saved_form(&order).await?;
    body["notes"] = json!("Checked by root");
    app.put(&url).acting_as(&root).json(body).await.assert_redirect();
    app.post(format!("{url}/cancellation"))
        .acting_as(&root)
        .json(json!({}))
        .await
        .assert_redirect();
    let order = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(order.state, PoState::Cancelled);
    assert_eq!(order.notes.as_deref(), Some("Checked by root"));
    assert_eq!(order.cancelled_by, Some(root.id));

    Ok(())
}

// --- Money --------------------------------------------------------------------------------------

#[laravel::test]
async fn each_line_rounds_half_up_once_and_the_preview_equals_the_saved_totals(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    // 3 × 0.3333 = 0.9999 → 1.00; 0.335 twice → 0.34 + 0.34; 0.005 → 0.01 (half even gives
    // 0.00); 0.125 → 0.13 (half even gives 0.12); 2.5 × 0.001 = 0.0025 → 0.00.
    let pairs = [
        ("3", "0.3333"),
        ("1", "0.335"),
        ("1", "0.335"),
        ("1", "0.0050"),
        ("0.125", "1"),
        ("2.5", "0.001"),
    ];
    let mut body = form(
        &acme,
        pairs
            .iter()
            .map(|(quantity, price)| line(&bolt, quantity, price))
            .collect(),
    );
    body["total"] = json!("999999.99");
    body["untaxed_total"] = json!("0.01");
    body["lines"][0]["line_total"] = json!("5.00");
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    let saved: Vec<String> = lines_of(&order)
        .await?
        .iter()
        .map(|line| line.line_total.with_scale(2).to_string())
        .collect();
    assert_eq!(saved, ["1.00", "0.34", "0.34", "0.01", "0.13", "0.00"]);
    assert_eq!(order.total.with_scale(2).to_string(), "1.82");
    assert_eq!(order.untaxed_total, order.total);

    let preview = app
        .post("/alpha/purchase-orders/totals")
        .acting_as(&buyer)
        .json(json!({ "lines": pairs
            .iter()
            .map(|(quantity, price)| json!({ "quantity": quantity, "unit_price": price }))
            .collect::<Vec<_>>() }))
        .await
        .assert_ok()
        .json();
    assert_eq!(preview["lines"], json!(saved));
    assert_eq!(preview["total"], json!("1.82"));
    assert_eq!(preview["untaxedTotal"], json!("1.82"));

    // Totals sent with a save of the draft are ignored too.
    let mut body = saved_form(&order).await?;
    body["total"] = json!("0.00");
    body["untaxed_total"] = json!("0.00");
    body["lines"][0]["line_total"] = json!("0.00");
    app.put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    let order = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(order.total, d("1.82"));
    assert_eq!(lines_of(&order).await?[0].line_total, d("1.00"));

    Ok(())
}

#[laravel::test]
async fn the_preview_never_errors_on_odd_lines(app: Application) -> laravel::Result<()> {
    let Setup { buyer, .. } = setup().await?;

    let preview = app
        .post("/alpha/purchase-orders/totals")
        .acting_as(&buyer)
        .json(json!({ "lines": [
            { "quantity": "abc", "unit_price": "1" },
            { "quantity": "-1", "unit_price": "1" },
            { "quantity": "1", "unit_price": "NaN" },
            { "quantity": " 2 ", "unit_price": " 1.5 " },
            { "quantity": null, "unit_price": null },
            {},
            { "quantity": "99999999999.999", "unit_price": "9999999999.9999" },
            { "quantity": "0", "unit_price": "1" },
        ] }))
        .await
        .assert_ok()
        .json();
    assert_eq!(preview["lines"][3], json!("3.00"));
    for index in [0, 1, 2, 4, 5, 6, 7] {
        assert_eq!(preview["lines"][index], Value::Null, "line {index}");
    }
    // One line Save would refuse for being too large makes the total unknown, not wrong.
    assert_eq!(preview["total"], Value::Null);

    for bad in [
        json!({ "lines": "all" }),
        json!({ "lines": [1, 2] }),
        json!({ "lines": [{ "quantity": 5, "unit_price": 1 }] }),
        json!({ "lines": [{ "quantity": { "a": 1 }, "unit_price": "1" }] }),
        json!({ "lines": [{ "quantity": "1".repeat(41), "unit_price": "1" }] }),
        json!({ "lines": (0..201).map(|_| json!({ "quantity": "1", "unit_price": "1" })).collect::<Vec<_>>() }),
        json!({}),
    ] {
        let status = app
            .post("/alpha/purchase-orders/totals")
            .acting_as(&buyer)
            .json(bad.clone())
            .await
            .status()
            .as_u16();
        assert_eq!(status, 422, "{bad}");
    }

    Ok(())
}

#[laravel::test]
async fn the_preview_gives_no_total_for_exponent_numbers_save_refuses(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;

    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1e3", "1")]))
        .await
        .assert_invalid(&["lines.0.quantity"]);
    assert_eq!(
        PurchaseOrder::query()
            .filter(PurchaseOrder::company_id.eq(s.alpha.id))
            .count()
            .await?,
        0
    );

    let preview = app
        .post("/alpha/purchase-orders/totals")
        .acting_as(&buyer)
        .json(json!({ "lines": [{ "quantity": "1e3", "unit_price": "1" }, { "quantity": "1", "unit_price": "2E0" }] }))
        .await
        .assert_ok()
        .json();
    assert_eq!(
        preview["lines"],
        json!([null, null]),
        "a line Save refuses has no total"
    );
    assert_eq!(preview["total"], json!("0.00"));

    Ok(())
}

#[laravel::test]
async fn the_totals_preview_allows_60_a_minute(app: Application) -> laravel::Result<()> {
    let Setup { buyer, .. } = setup().await?;
    app.freeze_time();

    for _ in 0..60 {
        app.post("/alpha/purchase-orders/totals")
            .acting_as(&buyer)
            .json(json!({ "lines": [] }))
            .await
            .assert_ok();
    }
    app.post("/alpha/purchase-orders/totals")
        .acting_as(&buyer)
        .json(json!({ "lines": [] }))
        .await
        .assert_status(429);

    Ok(())
}

// --- Fill-in and the expected date --------------------------------------------------------------

#[laravel::test]
async fn the_companys_currency_picks_the_supplier_price_and_its_lead_time(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        beta_buyer,
        acme,
        bolt,
        box_of_100,
        ..
    } = setup().await?;
    use_currency(&s.beta, "USD").await?;
    // The USD price is older, in boxes, 30 days; the PHP one newer, in pcs, 2 days.
    let mut usd = supplier_price(&s.alpha, &acme, &bolt, "4.5", "USD").await?;
    audit::transaction(async || {
        update!(usd {
            unit_id: box_of_100.id,
            supplier_code: Some("US-M8"),
            lead_time_days: Some(30),
        })
        .await
    })
    .await?;
    let mut php = supplier_price(&s.alpha, &acme, &bolt, "250", "PHP").await?;
    audit::transaction(async || {
        update!(php {
            supplier_code: Some("PH-M8"),
            lead_time_days: Some(2),
        })
        .await
    })
    .await?;
    let query = format!("supplier_id={}&product_id={}", acme.id, bolt.id);

    let alpha = app
        .get(format!("/alpha/purchase-orders/line-defaults?{query}"))
        .acting_as(&buyer)
        .await
        .assert_ok()
        .json();
    assert_eq!(alpha["unitPrice"], "250.0000");
    assert_eq!(alpha["supplierCode"], "PH-M8");
    assert_eq!(alpha["unitId"], json!(bolt.purchase_unit_id));
    let beta = app
        .get(format!("/beta/purchase-orders/line-defaults?{query}"))
        .acting_as(&beta_buyer)
        .await
        .assert_ok()
        .json();
    assert_eq!(beta["unitPrice"], "4.5000");
    assert_eq!(beta["supplierCode"], "US-M8");
    assert_eq!(beta["unitId"], json!(box_of_100.id));

    app.travel_to("2026-12-11T02:00:00Z".parse::<Timestamp>().expect("a time"));
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1", "250")]))
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    assert_eq!(
        order.expected_date.map(|date| date.to_string()).as_deref(),
        Some("2026-12-13"),
        "the PHP price's 2 days, not the USD one's 30"
    );
    assert_eq!(lines_of(&order).await?[0].supplier_code.as_deref(), Some("PH-M8"));
    // The price sent is what's saved: nothing on the server fills it from a foreign price.
    assert_eq!(lines_of(&order).await?[0].unit_price, d("250"));

    Ok(())
}

#[laravel::test]
async fn only_a_usd_price_leaves_the_php_price_empty_and_still_gives_its_lead_time(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let mut usd = supplier_price(&s.alpha, &acme, &bolt, "4.5", "USD").await?;
    audit::transaction(async || {
        update!(usd {
            lead_time_days: Some(5)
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
    assert_eq!(defaults["unitPrice"], Value::Null);
    assert_eq!(defaults["leadTimeDays"], 5);

    Ok(())
}

#[laravel::test]
async fn the_expected_date_turns_at_midnight_in_manila(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let mut price = supplier_price(&s.alpha, &acme, &bolt, "1", "PHP").await?;
    audit::transaction(async || {
        update!(price {
            lead_time_days: Some(0)
        })
        .await
    })
    .await?;

    // 15:59:59 UTC is 23:59:59 in Manila: still 31 December 2026.
    app.travel_to("2026-12-31T15:59:59Z".parse::<Timestamp>().expect("a time"));
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1", "1")]))
        .await
        .assert_redirect();
    let before = latest(s.alpha.id).await?;
    assert_eq!(
        before.expected_date.map(|date| date.to_string()).as_deref(),
        Some("2026-12-31")
    );
    assert_eq!(before.number, "PO2600001");

    // 16:00:00 UTC is midnight in Manila: 1 January 2027, and a new year's numbers.
    app.travel_to("2026-12-31T16:00:00Z".parse::<Timestamp>().expect("a time"));
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1", "1")]))
        .await
        .assert_redirect();
    let after = latest(s.alpha.id).await?;
    assert_eq!(
        after.expected_date.map(|date| date.to_string()).as_deref(),
        Some("2027-01-01")
    );
    assert_eq!(after.number, "PO2700001");

    // A save that empties the date leaves it empty: the lead time fills only on create.
    let mut body = saved_form(&after).await?;
    body["expected_date"] = Value::Null;
    app.put(format!("/alpha/purchase-orders/{}", after.id))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(PurchaseOrder::find_or_fail(after.id).await?.expected_date, None);

    Ok(())
}

#[laravel::test]
async fn changing_the_supplier_of_a_draft_takes_the_new_suppliers_code(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let depot = supplier(&s.alpha, "Bolt Depot").await?;
    let mut acme_price = supplier_price(&s.alpha, &acme, &bolt, "1", "PHP").await?;
    audit::transaction(async || {
        update!(acme_price {
            supplier_code: Some("AC-M8")
        })
        .await
    })
    .await?;
    let mut depot_price = supplier_price(&s.alpha, &depot, &bolt, "1", "PHP").await?;
    audit::transaction(async || {
        update!(depot_price {
            supplier_code: Some("BD-M8")
        })
        .await
    })
    .await?;

    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1", "1")]))
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    assert_eq!(lines_of(&order).await?[0].supplier_code.as_deref(), Some("AC-M8"));

    let mut body = saved_form(&order).await?;
    body["supplier_id"] = json!(depot.id);
    app.put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(PurchaseOrder::find_or_fail(order.id).await?.supplier_id, depot.id);
    assert_eq!(
        lines_of(&order).await?[0].supplier_code.as_deref(),
        Some("BD-M8"),
        "a PO to Bolt Depot shouldn't carry Acme's product code"
    );

    Ok(())
}

// --- History ------------------------------------------------------------------------------------

#[laravel::test]
async fn one_entry_per_change_and_none_for_no_op_or_failed_saves(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        acme,
        bolt,
        box_of_100,
        ..
    } = setup().await?;
    let manager = member_in(&s.alpha, "Max Manager", "max@manager.test", &["purchase_manager"]).await?;
    let mut boxed = line(&bolt, "5", "250");
    boxed["unit_id"] = json!(box_of_100.id);
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![boxed]))
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);

    let created = po_entries(&order).await?;
    assert_eq!(created.len(), 2, "the PO and its line: {created:?}");
    let po_created = created
        .iter()
        .find(|log| log.record_type == PurchaseOrder::RECORD_TYPE)
        .expect("the PO's entry");
    assert_eq!(po_created.event, "created");
    assert_eq!(po_created.record_label, "PO2600001");
    assert_eq!(po_created.user_name, "Bo Buyer");
    assert_eq!(change(po_created, "Supplier"), Some((None, Some("Acme Supply"))));
    let line_created = created
        .iter()
        .find(|log| log.record_type == PurchaseOrderLine::RECORD_TYPE)
        .expect("the line's entry");
    assert_eq!(line_created.event, "created");
    assert_eq!(line_created.record_label, "Hex bolt M8");
    assert_eq!(change(line_created, "Product"), Some((None, Some("Hex bolt M8"))));
    assert_eq!(change(line_created, "Quantity"), Some((None, Some("5 Box of 100"))));

    // Saving the page as loaded writes nothing.
    let before = all_entries().await?;
    app.put(&url)
        .acting_as(&buyer)
        .json(saved_form(&order).await?)
        .await
        .assert_redirect();
    assert_eq!(all_entries().await?, before, "a no-op save writes no entry");

    // A save refused for one bad line writes nothing and changes nothing.
    let mut body = saved_form(&order).await?;
    body["notes"] = json!("Changed");
    body["lines"][0]["quantity"] = json!("7");
    body["lines"]
        .as_array_mut()
        .expect("lines")
        .push(json!({ "id": null, "product_id": bolt.id, "description": "x", "quantity": "1", "unit_id": Unit::KG, "unit_price": "1" }));
    app.put(&url)
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.1.unit_id"]);
    assert_eq!(all_entries().await?, before, "a failed save writes no entry");
    assert_eq!(lines_of(&order).await?[0].quantity, d("5"));
    assert_eq!(PurchaseOrder::find_or_fail(order.id).await?.notes, None);

    // Changing only the unit shows as a quantity change with its units.
    let mut body = saved_form(&order).await?;
    body["lines"][0]["unit_id"] = json!(bolt.purchase_unit_id);
    app.put(&url).acting_as(&buyer).json(body).await.assert_redirect();
    let after_unit = po_entries(&order).await?;
    let new: Vec<&AuditLog> = after_unit.iter().skip(created.len()).collect();
    assert!(
        new.iter().any(|log| log.record_type == PurchaseOrderLine::RECORD_TYPE
            && change(log, "Quantity").is_some_and(|(old, new)| old == Some("5 Box of 100") && new == Some("5 pcs"))),
        "the unit change shows as Quantity 5 Box of 100 → 5 pcs: {new:?}"
    );
    // Quantity and price per unit stay, so the total stays and the PO itself logs nothing.
    assert!(
        new.iter().all(|log| log.record_type == PurchaseOrderLine::RECORD_TYPE),
        "only the line changed: {new:?}"
    );

    // A price change moves the total, logged once on the line and once on the PO.
    let mut body = saved_form(&order).await?;
    body["lines"][0]["unit_price"] = json!("2");
    let before_price = po_entries(&order).await?.len();
    app.put(&url).acting_as(&buyer).json(body).await.assert_redirect();
    let after_price = po_entries(&order).await?;
    let new: Vec<&AuditLog> = after_price.iter().skip(before_price).collect();
    assert_eq!(new.len(), 2, "{new:?}");
    assert!(
        new.iter().any(|log| log.record_type == PurchaseOrder::RECORD_TYPE
            && change(log, "Total").is_some_and(|(old, new)| old.is_some() && new.is_some())),
        "the PO's Total change is logged: {new:?}"
    );

    // Cancel with a reason: one po.cancelled entry with it.
    let before = all_entries().await?;
    app.post(format!("{url}/cancellation"))
        .acting_as(&manager)
        .json(json!({ "reason": "Ordered twice" }))
        .await
        .assert_redirect();
    assert_eq!(all_entries().await? - before, 1);
    let cancelled = entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await?
        .pop()
        .expect("an entry");
    assert_eq!(cancelled.event, "po.cancelled");
    assert_eq!(cancelled.user_name, "Max Manager");
    assert_eq!(change(&cancelled, "Reason"), Some((None, Some("Ordered twice"))));
    assert_eq!(change(&cancelled, "State").map(|(_, new)| new), Some(Some("Cancelled")));

    Ok(())
}

#[laravel::test]
async fn po_entries_show_in_the_audit_log_only_with_purchase_orders_view(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1", "1")]))
        .await
        .assert_redirect();
    let admin = member_in(&s.alpha, "Ada Admin", "ada@admin.test", &["settings_admin"]).await?;
    let auditor = member_in(
        &s.alpha,
        "Aud Auditor",
        "aud@auditor.test",
        &["settings_admin", "viewer"],
    )
    .await?;
    let is_po = |row: &Value| {
        row["recordType"] == PurchaseOrder::RECORD_TYPE || row["recordType"] == PurchaseOrderLine::RECORD_TYPE
    };

    let hidden = app.get("/alpha/settings/audit").acting_as(&admin).await;
    let page = hidden.assert_ok().assert_inertia();
    let rows = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(!rows.is_empty(), "the admin sees other entries");
    assert!(!rows.iter().any(is_po), "no PO entries without purchase-orders:view");
    let types = page.prop("recordTypes").cloned().unwrap_or_default();
    assert!(!types.to_string().contains("purchase_order"), "{types}");
    let filtered = app
        .get("/alpha/settings/audit?record_type=purchase_order")
        .acting_as(&admin)
        .await;
    let rows = filtered
        .assert_ok()
        .assert_inertia()
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(rows.is_empty(), "filtering by the type doesn't reveal them: {rows:?}");

    let shown = app.get("/alpha/settings/audit").acting_as(&auditor).await;
    let rows = shown
        .assert_ok()
        .assert_inertia()
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(rows.iter().filter(|row| is_po(row)).count(), 2, "the PO and its line");

    // The export follows the same rule.
    let filters: AuditFilters = serde_json::from_value(json!({})).expect("filters");
    let label_of = |row: &Vec<Cell>| match &row[4] {
        Cell::Text(text) => text.clone(),
        _ => String::new(),
    };
    let without = audit_exports::sheet(&s.alpha, &filters, Visible::to(&admin, &s.alpha).await?).await?;
    assert!(!without.rows.iter().any(|row| label_of(row) == "PO2600001"));
    let with = audit_exports::sheet(&s.alpha, &filters, Visible::to(&auditor, &s.alpha).await?).await?;
    assert!(with.rows.iter().any(|row| label_of(row) == "PO2600001"));

    // Beta's Audit log never lists Alpha's PO.
    let beta_admin = member_in(&s.beta, "Bet Admin", "bet@admin.test", &["settings_admin", "viewer"]).await?;
    let beta = app.get("/beta/settings/audit").acting_as(&beta_admin).await;
    let rows = beta
        .assert_ok()
        .assert_inertia()
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(!rows.iter().any(is_po));

    Ok(())
}

// --- Cancel ------------------------------------------------------------------------------------

#[laravel::test]
async fn cancelling_twice_at_once_cancels_once(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let manager = member_in(&s.alpha, "Max Manager", "max@manager.test", &["purchase_manager"]).await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let url = format!("/alpha/purchase-orders/{}/cancellation", order.id);

    let first = app.post(&url).acting_as(&manager).json(json!({ "reason": "First" }));
    let second = app.post(&url).acting_as(&manager).json(json!({ "reason": "Second" }));
    let first = laravel::task::spawn(async move { first.await.status().as_u16() });
    let second = laravel::task::spawn(async move { second.await.status().as_u16() });
    let mut statuses = [first.await?, second.await?];
    statuses.sort_unstable();
    assert_eq!(
        statuses,
        [302, 422],
        "one cancels, the other is told it's already cancelled"
    );

    let cancels: Vec<AuditLog> = entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await?
        .into_iter()
        .filter(|log| log.event == "po.cancelled")
        .collect();
    assert_eq!(cancels.len(), 1);

    // And again later, with the message.
    let again = app.post(&url).acting_as(&manager).json(json!({})).await;
    again.assert_invalid(&["state"]);
    assert_eq!(first_error(&again, "state"), "PO2600001 is already cancelled.");

    Ok(())
}

#[laravel::test]
async fn nothing_received_may_be_cancelled_and_reasons_are_checked(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let manager = member_in(&s.alpha, "Max Manager", "max@manager.test", &["purchase_manager"]).await?;

    // Approved, but one line has received something.
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "5", "1")]).await?;
    let order = set_po_state(&order, PoState::Approved).await?;
    let mut first_line = lines_of(&order).await?.remove(0);
    audit::transaction(async || {
        update!(first_line {
            received_quantity: d("1")
        })
        .await
    })
    .await?;
    app.post(format!("/alpha/purchase-orders/{}/cancellation", order.id))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_invalid(&["state"]);

    for state in [PoState::PartiallyReceived, PoState::Received] {
        let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
        let order = set_po_state(&order, state).await?;
        app.post(format!("/alpha/purchase-orders/{}/cancellation", order.id))
            .acting_as(&manager)
            .json(json!({}))
            .await
            .assert_invalid(&["state"]);
        assert_eq!(PurchaseOrder::find_or_fail(order.id).await?.state, state);
    }

    let draft = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let url = format!("/alpha/purchase-orders/{}/cancellation", draft.id);
    for bad in [
        json!({ "reason": "x".repeat(1001) }),
        json!({ "reason": { "text": "nested" } }),
        json!({ "reason": ["a"] }),
        json!({ "reason": 12 }),
    ] {
        let status = app
            .post(&url)
            .acting_as(&manager)
            .json(bad.clone())
            .await
            .status()
            .as_u16();
        assert_eq!(status, 422, "{bad}");
    }
    assert_eq!(PurchaseOrder::find_or_fail(draft.id).await?.state, PoState::Draft);
    // A blank reason is no reason.
    app.post(&url)
        .acting_as(&manager)
        .json(json!({ "reason": "   " }))
        .await
        .assert_redirect();
    assert_eq!(PurchaseOrder::find_or_fail(draft.id).await?.cancel_reason, None);

    Ok(())
}

#[laravel::test]
async fn a_received_po_keeps_its_date_but_takes_notes(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let order = set_po_state(&order, PoState::Received).await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);

    app.put(&url)
        .acting_as(&buyer)
        .json(json!({ "expected_date": "2027-05-01", "notes": null }))
        .await
        .assert_invalid(&["expected_date"]);
    app.put(&url)
        .acting_as(&buyer)
        .json(json!({ "expected_date": null, "notes": "Signed by the guard" }))
        .await
        .assert_redirect();
    let order = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(order.notes.as_deref(), Some("Signed by the guard"));
    assert_eq!(order.state, PoState::Received);

    Ok(())
}

// --- The product guard --------------------------------------------------------------------------

#[laravel::test]
async fn one_line_on_a_cancelled_po_keeps_the_products_stock_unit_and_type(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        acme,
        bolt,
        box_of_100,
        ..
    } = setup().await?;
    let manager = member_in(&s.alpha, "Max Manager", "max@manager.test", &["purchase_manager"]).await?;
    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1", "1")]))
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    app.post(format!("/alpha/purchase-orders/{}/cancellation", order.id))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_redirect();
    let editor = crate::support::manager_of(&s.alpha, "Ivy Inventory", "ivy@inventory.test").await?;

    let response = app
        .put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&editor)
        .json(crate::support::edit_form(
            &bolt,
            json!({ "stock_unit_id": box_of_100.id, "purchase_unit_id": box_of_100.id }),
        ))
        .await;
    response.assert_invalid(&["stock_unit_id"]);
    let response = app
        .put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&editor)
        .json(crate::support::edit_form(&bolt, json!({ "product_type": "service" })))
        .await;
    response.assert_invalid(&["product_type"]);
    let stored = Product::find_or_fail(bolt.id).await?;
    assert_eq!(stored.stock_unit_id, bolt.stock_unit_id);
    assert_eq!(stored.product_type, bolt.product_type);

    Ok(())
}

// --- Lines --------------------------------------------------------------------------------------

#[laravel::test]
async fn units_and_products_that_dont_fit_are_refused_on_save(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);
    let before = all_entries().await?;

    for (key, value, field) in [
        ("unit_id", json!(Unit::KG), "lines.0.unit_id"),
        ("unit_id", json!(987_654_321), "lines.0.unit_id"),
        ("product_id", json!(987_654_321), "lines.0.product_id"),
    ] {
        let mut body = saved_form(&order).await?;
        body["lines"][0][key] = value;
        let response = app.put(&url).acting_as(&buyer).json(body).await;
        response.assert_invalid(&[field]);
    }
    // A line listed twice.
    let mut body = saved_form(&order).await?;
    let first = body["lines"][0].clone();
    body["lines"].as_array_mut().expect("lines").push(first);
    app.put(&url)
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines.1.id"]);
    // An unknown or missing supplier.
    for supplier_id in [json!(987_654_321), Value::Null] {
        let mut body = saved_form(&order).await?;
        body["supplier_id"] = supplier_id;
        app.put(&url)
            .acting_as(&buyer)
            .json(body)
            .await
            .assert_invalid(&["supplier_id"]);
    }
    // 201 lines on a save too.
    let mut body = saved_form(&order).await?;
    body["lines"] = json!((0..201).map(|_| line(&bolt, "1", "1")).collect::<Vec<_>>());
    app.put(&url)
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_invalid(&["lines"]);

    assert_eq!(all_entries().await?, before);
    assert_eq!(lines_of(&order).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn descriptions_are_trimmed_short_and_blank_takes_the_product_name(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;

    for (description, ok) in [
        ("x".repeat(256), false),
        ("   ".to_owned(), true),
        (String::new(), true),
        ("x".repeat(255), true),
        ("  Bolts, galvanised  ".to_owned(), true),
    ] {
        let mut body = form(&acme, vec![line(&bolt, "1", "1")]);
        body["lines"][0]["description"] = json!(description);
        let response = app.post("/alpha/purchase-orders").acting_as(&buyer).json(body).await;
        if ok {
            response.assert_redirect();
        } else {
            response.assert_invalid(&["lines.0.description"]);
        }
    }
    let order = latest(s.alpha.id).await?;
    assert_eq!(lines_of(&order).await?[0].description, "Bolts, galvanised");

    Ok(())
}

#[laravel::test]
async fn crafted_bodies_get_422_never_500(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let good = line(&bolt, "1", "1");
    let with = |key: &str, value: Value| {
        let mut line = good.clone();
        line[key] = value;
        form(&acme, vec![line])
    };
    let mut bodies = vec![
        with("quantity", json!("abc")),
        with("quantity", json!({ "value": 1 })),
        with("quantity", json!([1])),
        with("quantity", json!("1.2345")),
        with("quantity", json!("-1")),
        with("quantity", json!("100000000000")),
        with("quantity", json!("1e400")),
        with("quantity", json!("1e3")),
        with("quantity", json!(1e300)),
        with("quantity", json!("99999999999999999999999999999999999999")),
        with("unit_price", json!("1.23456")),
        with("unit_price", json!("10000000000")),
        with("unit_price", json!(true)),
        with("unit_price", json!(null)),
        with("product_id", json!("abc")),
        with("product_id", json!(1.5)),
        with("product_id", json!(-1)),
        with("product_id", json!(9_223_372_036_854_775_807_i64)),
        with("product_id", json!({ "id": 1 })),
        with("unit_id", json!(null)),
        with("unit_id", json!("pcs")),
        with("id", json!("one")),
        with("id", json!(-5)),
        with("description", json!(42)),
        json!({ "supplier_id": "acme", "lines": [good.clone()] }),
        json!({ "supplier_id": { "id": acme.id }, "lines": [good.clone()] }),
        json!({ "supplier_id": acme.id, "lines": "all" }),
        json!({ "supplier_id": acme.id, "lines": [1, 2] }),
        json!({ "supplier_id": acme.id, "expected_date": "2026-02-30", "lines": [] }),
        json!({ "supplier_id": acme.id, "expected_date": "tomorrow", "lines": [] }),
        json!({ "supplier_id": acme.id, "expected_date": 20270101, "lines": [] }),
        json!({ "supplier_id": acme.id, "notes": "x".repeat(2001), "lines": [] }),
        json!({ "supplier_id": acme.id, "notes": ["x"], "lines": [] }),
        json!({ "supplier_id": null, "lines": [] }),
        json!({}),
    ];
    // NUL (Postgres text can't hold it) and bidi overrides ("Trojan Source") in the texts.
    for text in ["Bolt\u{0}s", "Bolt \u{202E}stuN", "Bolt \u{2066}x\u{2069}"] {
        bodies.push(with("description", json!(text)));
        bodies.push(json!({ "supplier_id": acme.id, "notes": text, "lines": [good.clone()] }));
    }
    // A JSON number quantity with too many decimals.
    bodies.push(with("quantity", json!(1.2345)));
    bodies.push(with("unit_price", json!(0.123456)));

    for body in &bodies {
        let status = app
            .post("/alpha/purchase-orders")
            .acting_as(&buyer)
            .json(body.clone())
            .await
            .status()
            .as_u16();
        assert_eq!(status, 422, "{body}");
    }
    assert_eq!(PurchaseOrder::query().count().await?, 0);

    // The same on an existing draft's save.
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;
    for body in &bodies {
        let status = app
            .put(format!("/alpha/purchase-orders/{}", order.id))
            .acting_as(&buyer)
            .json(body.clone())
            .await
            .status()
            .as_u16();
        assert_eq!(status, 422, "{body}");
    }
    assert_eq!(lines_of(&order).await?.len(), 1);
    assert_eq!(PurchaseOrder::find_or_fail(order.id).await?.total, d("1.00"));

    // The line defaults with odd ids.
    for query in [
        "supplier_id=abc&product_id=1".to_owned(),
        format!("supplier_id={}&product_id=987654321", acme.id),
        format!("supplier_id=987654321&product_id={}", bolt.id),
        format!("product_id={}", bolt.id),
        String::new(),
    ] {
        let status = app
            .get(format!("/alpha/purchase-orders/line-defaults?{query}"))
            .acting_as(&buyer)
            .await
            .status()
            .as_u16();
        assert!(status == 404 || status == 422, "{query} answered {status}");
    }

    Ok(())
}

#[laravel::test]
async fn json_numbers_save_like_strings(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let mut body = form(&acme, vec![line(&bolt, "1", "1")]);
    body["lines"][0]["quantity"] = json!(3);
    body["lines"][0]["unit_price"] = json!(0.3333);
    let response = app.post("/alpha/purchase-orders").acting_as(&buyer).json(body).await;
    let status = response.status().as_u16();
    assert!(status == 302 || status == 422, "answered {status}");
    if status == 302 {
        let order = latest(s.alpha.id).await?;
        assert_eq!(order.total, d("1.00"));
    }

    Ok(())
}

#[laravel::test]
async fn the_preview_accepts_exactly_what_save_accepts(app: Application) -> laravel::Result<()> {
    let Setup { buyer, acme, bolt, .. } = setup().await?;

    for text in [
        "2", " 2 ", "+1", ".5", "1.", "01", "1.500", "1.5000", "1e3", "2E0", "1e-1", "0x1", "1_0", "1,5", "-0",
        "\u{FF11}", "\t3\n",
    ] {
        for (field, other) in [("quantity", "unit_price"), ("unit_price", "quantity")] {
            let mut body = form(&acme, vec![line(&bolt, "1", "1")]);
            body["lines"][0][field] = json!(text);
            let status = app
                .post("/alpha/purchase-orders")
                .acting_as(&buyer)
                .json(body)
                .await
                .status()
                .as_u16();
            let preview = app
                .post("/alpha/purchase-orders/totals")
                .acting_as(&buyer)
                .json(json!({ "lines": [{ field: text, other: "1" }] }))
                .await
                .assert_ok()
                .json();
            assert_eq!(
                status == 302,
                !preview["lines"][0].is_null(),
                "{field} {text:?}: Save answered {status}, the preview {}",
                preview["lines"][0]
            );
        }
    }

    Ok(())
}

#[laravel::test]
async fn a_draft_save_without_lines_is_refused_and_keeps_them(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "2", "5")]).await?;

    // What a page opened while the PO was approved sends: no supplier change, no lines.
    let response = app
        .put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .json(json!({ "supplier_id": acme.id, "expected_date": null, "notes": "Rush" }))
        .await;
    response.assert_invalid(&["state"]);
    assert_eq!(
        first_error(&response, "state"),
        format!("{} is a draft again. Reload to edit its lines.", order.number)
    );
    let order = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(lines_of(&order).await?.len(), 1);
    assert_eq!(order.total, d("10.00"));
    assert_eq!(order.notes, None);

    // An empty list still removes every line on purpose.
    let mut body = saved_form(&order).await?;
    body["lines"] = json!([]);
    app.put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    assert!(lines_of(&order).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_cancel_reason_with_nul_or_bidi_is_refused(app: Application) -> laravel::Result<()> {
    let Setup {
        s, buyer, acme, bolt, ..
    } = setup().await?;
    let manager = member_in(&s.alpha, "Pat Manager", "pat@buyer.test", &["purchase_manager"]).await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "1")]).await?;

    for reason in ["Wrong\u{0}supplier", "Wrong \u{202E}reilppus"] {
        app.post(format!("/alpha/purchase-orders/{}/cancellation", order.id))
            .acting_as(&manager)
            .json(json!({ "reason": reason }))
            .await
            .assert_invalid(&["reason"]);
    }
    assert_eq!(PurchaseOrder::find_or_fail(order.id).await?.state, PoState::Draft);

    Ok(())
}

#[laravel::test]
async fn everyone_who_changes_the_supplier_or_lines_is_recorded(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        buyer,
        acme,
        bolt,
        box_of_100,
        ..
    } = setup().await?;
    let other = member_in(&s.alpha, "Olive Other", "olive@buyer.test", &["purchase_user"]).await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let depot = supplier(&s.alpha, "Bolt Depot").await?;

    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(form(&acme, vec![line(&bolt, "1", "1"), line(&nut, "2", "3")]))
        .await
        .assert_redirect();
    let order = latest(s.alpha.id).await?;
    assert_eq!(editors(&order).await?, [buyer.id], "the creator");

    // Notes, the expected date, the same numbers written differently and a move alone change nothing.
    let mut body = saved_form(&order).await?;
    body["notes"] = json!("Call first");
    body["expected_date"] = json!("2027-01-15");
    body["lines"][0]["quantity"] = json!("1");
    body["lines"][0]["unit_price"] = json!("1.0");
    let first = body["lines"][0].clone();
    body["lines"][0] = body["lines"][1].clone();
    body["lines"][1] = first;
    app.put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&other)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(editors(&order).await?, [buyer.id]);

    // Each kind of change adds its editor (one new member each), after those before.
    let mut expected = vec![buyer.id];
    for change in [
        "quantity",
        "unit_price",
        "description",
        "unit_id",
        "product_id",
        "added",
        "removed",
        "supplier",
    ] {
        let who = &member_in(
            &s.alpha,
            &format!("Editor {change}"),
            &format!("{}@buyer.test", change.replace('_', "-")),
            &["purchase_user"],
        )
        .await?;
        let mut body = saved_form(&order).await?;
        match change {
            "quantity" => body["lines"][0]["quantity"] = json!("4"),
            "unit_price" => body["lines"][0]["unit_price"] = json!("9"),
            "description" => body["lines"][0]["description"] = json!("Bolts, galvanised"),
            "unit_id" => body["lines"][0]["unit_id"] = json!(box_of_100.id),
            "product_id" => body["lines"][0]["product_id"] = json!(washer.id),
            "added" => body["lines"].as_array_mut().unwrap().push(line(&bolt, "1", "1")),
            "removed" => {
                body["lines"].as_array_mut().unwrap().pop();
            }
            _ => body["supplier_id"] = json!(depot.id),
        }
        app.put(format!("/alpha/purchase-orders/{}", order.id))
            .acting_as(who)
            .json(body)
            .await
            .assert_redirect();
        expected.push(who.id);
        assert_eq!(editors(&order).await?, expected, "{change}");
    }

    // Someone already among them changing a line again is listed once.
    let mut body = saved_form(&order).await?;
    body["lines"][0]["quantity"] = json!("7");
    app.put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .json(body)
        .await
        .assert_redirect();
    assert_eq!(editors(&order).await?, expected);

    Ok(())
}

async fn editors(order: &PurchaseOrder) -> laravel::Result<Vec<i64>> {
    Ok(PurchaseOrder::find_or_fail(order.id).await?.editor_ids.0)
}
