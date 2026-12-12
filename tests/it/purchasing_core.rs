//! Sprint 14 slice 1, purchasing core: the schema's checks and keys, the money rules of PO lines,
//! supplier price lookups, still to receive and purchased, the expected date, used by and in use,
//! the type and stock unit guard, approval limits in `Grants`, the records registry, history and
//! its Audit log visibility, and `numbering::explain_taken_document_number`.

use std::collections::BTreeMap;

use crate::support::{
    TwoCompanies, contact_manager_of, edit_form, entries, gamma, group, join, main_location, manager_of, member_in,
    page_history, po_line, product, purchase_order, put_in_groups, receive, set_approval_limit, set_po_state, supplier,
    supplier_price, two_companies,
};
use app::access::{self, ApprovalLimit, Permission};
use app::audit;
use app::http::handlers::settings::audit_exports;
use app::http::handlers::settings::audit_logs::{AuditFilters, Visible};
use app::models::{
    Approval, ApprovalState, AuditLog, Company, Group, GroupUser, Partner, PoState, Product, PurchaseOrder,
    PurchaseOrderLine, SupplierPrice, Unit, User,
};
use app::numbering;
use app::purchasing::{self, LineDefaults};
use app::records::{self, RecordType, Target};
use laravel::db::{self, Json};
use laravel::model::{create, joined, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

fn at(time: &str) -> Timestamp {
    time.parse().expect("a timestamp")
}

fn refusal<T: std::fmt::Debug>(result: laravel::Result<T>) -> (String, String) {
    let error = result.expect_err("refused");
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("not a validation error: {error}"));
    let (field, messages) = invalid.errors().first().expect("an error");
    (field.clone(), messages[0].clone())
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

/// A PO row written straight to the table with a number of our choosing.
async fn raw_order(company: &Company, supplier: &Partner, number: &str) -> laravel::Result<PurchaseOrder> {
    audit::transaction(async || {
        create!(PurchaseOrder {
            company_id: company.id,
            number: number,
            supplier_id: supplier.id,
        })
        .await
    })
    .await
}

async fn open_approval(company: &Company, order: &PurchaseOrder, user: &User) -> laravel::Result<Approval> {
    create!(Approval {
        company_id: company.id,
        record_type: RecordType::PurchaseOrder,
        record_id: order.id,
        reasons: Json(Vec::new()),
        amount: order.total.clone(),
        requested_by: Some(user.id),
        requested_at: laravel::now().timestamp(),
    })
    .await
}

// ---------------------------------------------------------------------------------------------
// Schema
// ---------------------------------------------------------------------------------------------

fn check_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_check_violation(&error))
}

fn key_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_foreign_key_violation(&error))
}

fn unique_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_unique_violation(&error))
}

#[laravel::test]
async fn the_database_refuses_bad_lines(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;

    let line = async |quantity: &str, unit_price: &str, unit_id: i64| {
        audit::transaction(async || {
            create!(PurchaseOrderLine {
                company_id: s.alpha.id,
                purchase_order_id: order.id,
                position: 1,
                product_id: bolt.id,
                unit_category_id: bolt.unit_category_id,
                description: "Hex bolt M8",
                quantity: d(quantity),
                unit_id: unit_id,
                unit_factor: d("1"),
                unit_price: d(unit_price),
                line_total: d("0"),
            })
            .await
        })
        .await
    };
    assert!(check_violation(line("0", "1", Unit::PCS).await));
    assert!(check_violation(line("-1", "1", Unit::PCS).await));
    assert!(check_violation(line("1", "-0.0001", Unit::PCS).await));
    // A unit of another category than the product's.
    assert!(key_violation(line("1", "1", Unit::KG).await));
    let saved = line("0.001", "0", Unit::PCS).await?;

    // Received can't go below zero, and a unit always converts by a positive factor.
    let change = async |received: &str, factor: &str| {
        let mut saved = saved.clone();
        audit::transaction(async || {
            update!(saved {
                received_quantity: d(received),
                unit_factor: d(factor),
            })
            .await
        })
        .await
    };
    assert!(check_violation(change("-0.001", "1").await));
    assert!(check_violation(change("0", "0").await));
    assert!(check_violation(change("0", "-1").await));
    change("0.001", "100").await?;

    // Cancelled needs its time, and approved its approval time.
    let state = async |state: PoState| {
        let mut order = order.clone();
        audit::transaction(async || update!(order { state: state }).await).await
    };
    assert!(check_violation(state(PoState::Cancelled).await));
    assert!(check_violation(state(PoState::Approved).await));
    assert!(check_violation(state(PoState::Received).await));
    state(PoState::ToApprove).await?;

    Ok(())
}

#[laravel::test]
async fn the_database_holds_supplier_prices_to_their_rules(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;

    // One per supplier, product and currency; another currency is another price.
    assert!(unique_violation(
        supplier_price(&s.beta, &acme, &bolt, "13", "PHP").await
    ));
    let usd = supplier_price(&s.beta, &acme, &bolt, "0.25", "USD").await?;
    assert_eq!(usd.owner_company_id, s.beta.id);
    assert!(check_violation(supplier_price(&s.beta, &acme, &bolt, "1", "usd").await));

    let lead = async |days: i32| {
        let mut row = usd.clone();
        audit::transaction(async || {
            update!(row {
                lead_time_days: Some(days)
            })
            .await
        })
        .await
    };
    assert!(check_violation(lead(366).await));
    assert!(check_violation(lead(-1).await));
    lead(365).await?;
    lead(0).await?;

    let price = async |price: &str| {
        let mut row = usd.clone();
        audit::transaction(async || update!(row { price: d(price) }).await).await
    };
    assert!(check_violation(price("-1").await));
    price("0").await?;

    let minimum = async |quantity: &str| {
        let mut row = usd.clone();
        audit::transaction(async || {
            update!(row {
                min_quantity: Some(d(quantity))
            })
            .await
        })
        .await
    };
    assert!(check_violation(minimum("0").await));
    minimum("0.001").await?;

    let unit = async |unit_id: i64| {
        let mut row = usd.clone();
        audit::transaction(async || update!(row { unit_id: unit_id }).await).await
    };
    assert!(key_violation(unit(Unit::KG).await));
    unit(box_of_100.id).await?;

    Ok(())
}

#[laravel::test]
async fn the_database_keeps_one_open_approval_per_document(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    let ask = async || audit::transaction(async || open_approval(&s.alpha, &order, &s.alpha_user).await).await;

    let first = ask().await?;
    assert_eq!(first.state, ApprovalState::Open);
    assert!(unique_violation(ask().await));

    // Refused needs a reason, and a closed request its time.
    let now = laravel::now().timestamp();
    let close = async |state: ApprovalState, decided_at: Option<Timestamp>, note: Option<&str>| {
        let mut approval = first.clone();
        audit::transaction(async || {
            update!(approval {
                state: state,
                decided_at: decided_at,
                decision_note: note,
            })
            .await
        })
        .await
    };
    assert!(check_violation(
        close(ApprovalState::Refused, Some(now), Some("  ")).await
    ));
    assert!(check_violation(close(ApprovalState::Refused, Some(now), None).await));
    assert!(check_violation(close(ApprovalState::Withdrawn, None, None).await));
    close(ApprovalState::Withdrawn, Some(now), None).await?;

    // Once it's closed, the document may be asked again.
    ask().await?;

    Ok(())
}

#[laravel::test]
async fn the_open_approval_index_is_per_company(_app: Application) -> laravel::Result<()> {
    // `company_id` in the key: one company's open request can't block another's on the same
    // record type and id.
    let shape = db::query!("SELECT indexdef FROM pg_indexes WHERE indexname = 'approvals_one_open_per_record'")
        .select_as::<String>()
        .await?;
    assert_eq!(shape.len(), 1);
    assert!(shape[0].starts_with("CREATE UNIQUE INDEX"), "{}", shape[0]);
    assert!(
        shape[0].contains("(company_id, record_type, record_id) WHERE ((state)::text = 'open'::text)"),
        "{}",
        shape[0]
    );

    Ok(())
}

#[laravel::test]
async fn purchase_orders_have_no_keep_noted_trigger(_app: Application) -> laravel::Result<()> {
    // POs are never deleted (only cancelled), so they need no "archive it instead" guard.
    let triggers = db::query!(
        "SELECT tgname::text FROM pg_trigger \
         WHERE tgrelid = 'purchase_orders'::regclass AND NOT tgisinternal"
    )
    .select_as::<String>()
    .await?;
    assert!(!triggers.iter().any(|name| name.contains("keep_noted")), "{triggers:?}");

    Ok(())
}

#[laravel::test]
async fn composite_keys_refuse_links_across_companies(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let beta_order = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "2")]).await?;
    let alpha_order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;

    // An Alpha line on Beta's PO.
    let crossed = audit::transaction(async || {
        create!(PurchaseOrderLine {
            company_id: s.alpha.id,
            purchase_order_id: beta_order.id,
            position: 1,
            product_id: bolt.id,
            unit_category_id: bolt.unit_category_id,
            description: "Hex bolt M8",
            quantity: d("1"),
            unit_id: Unit::PCS,
            unit_factor: d("1"),
            unit_price: d("1"),
            line_total: d("1"),
        })
        .await
    })
    .await;
    assert!(key_violation(crossed));

    // Alpha's PO pointing at Beta's approval.
    let beta_approval = open_approval(&s.beta, &beta_order, &s.beta_user).await?;
    let point = async |approval_id: i64| {
        let mut order = alpha_order.clone();
        audit::transaction(async || {
            update!(order {
                approval_id: Some(approval_id)
            })
            .await
        })
        .await
    };
    assert!(key_violation(point(beta_approval.id).await));

    let alpha_approval = open_approval(&s.alpha, &alpha_order, &s.alpha_user).await?;
    point(alpha_approval.id).await?;

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Numbers
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn po_numbers_count_per_company(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let Setup { s, acme, bolt, .. } = setup().await?;
    let alpha_first = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    let beta_first = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "2")]).await?;
    let alpha_second = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![]).await?;
    assert_eq!(alpha_first.number, "PO2600001");
    assert_eq!(beta_first.number, "PO2600001");
    assert_eq!(alpha_second.number, "PO2600002");
    assert_eq!(alpha_first.state, PoState::Draft);

    Ok(())
}

#[laravel::test]
async fn a_taken_po_number_becomes_the_number_fields_error(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let Setup { s, acme, .. } = setup().await?;
    // Typed in (or another pattern printed it) before the counter got there.
    raw_order(&s.alpha, &acme, "PO2600001").await?;

    let saved = audit::transaction(async || {
        let number = numbering::next(&s.alpha, PurchaseOrder::NUMBER_CODE).await?;
        create!(PurchaseOrder {
            company_id: s.alpha.id,
            number: number,
            supplier_id: acme.id,
        })
        .await
    })
    .await;
    let explained = numbering::explain_taken_document_number(saved, "PO2600001", PurchaseOrder::NOUN).await;
    assert_eq!(
        refusal(explained),
        (
            "number".to_owned(),
            "PO2600001 was just taken by another purchase order. Save again.".to_owned()
        )
    );

    // The same number in another company is fine.
    raw_order(&s.beta, &acme, "PO2600001").await?;

    Ok(())
}

#[laravel::test]
async fn other_results_pass_through_explain_taken_document_number(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    open_approval(&s.alpha, &order, &s.alpha_user).await?;

    // Another unique index (one open approval per document) is not a taken number.
    let clash = audit::transaction(async || open_approval(&s.alpha, &order, &s.alpha_user).await).await;
    let error = numbering::explain_taken_document_number(clash, &order.number, PurchaseOrder::NOUN)
        .await
        .expect_err("still refused");
    assert!(error.downcast_ref::<InvalidInput>().is_none(), "{error}");
    assert!(db::is_unique_violation(&error));

    assert_eq!(
        numbering::explain_taken_document_number(Ok(7), "PO2600002", PurchaseOrder::NOUN).await?,
        7
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Money
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn line_totals_round_half_up_once_per_line(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;

    let thirds = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "3", "0.3333")]).await?;
    assert_eq!(thirds.total, d("1.00"));
    let line = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(thirds.id))
        .first_or_fail()
        .await?;
    assert_eq!(line.line_total.to_string(), "1.00");

    let halves = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "1", "0.335"), po_line(&nut, "1", "0.335")],
    )
    .await?;
    let stored = PurchaseOrder::find_or_fail(halves.id).await?;
    assert_eq!(stored.total.to_string(), "0.68");
    assert_eq!(stored.untaxed_total.to_string(), "0.68");

    // The three lines that make exactly 50,000.00 (the limit tests use them).
    let (one, a, b) = (d("1"), d("16666.67"), d("16666.66"));
    let totals = purchasing::totals([(&one, &a), (&one, &a), (&one, &b)]);
    assert_eq!(totals.total.to_string(), "50000.00");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Supplier price lookup and expected date
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_new_line_fills_in_from_the_supplier_price(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let mut price = supplier_price(&s.alpha, &acme, &bolt, "250", "PHP").await?;
    audit::transaction(async || {
        update!(price {
            unit_id: box_of_100.id,
            supplier_code: Some("AC-8"),
            min_quantity: Some(d("100")),
            lead_time_days: Some(7),
        })
        .await
    })
    .await?;

    let defaults = purchasing::line_defaults(&s.alpha, acme.id, &bolt).await?;
    assert_eq!(
        defaults,
        LineDefaults {
            unit_id: box_of_100.id,
            supplier_code: Some("AC-8".to_owned()),
            unit_price: Some(d("250.0000")),
            min_quantity: Some(d("100.000")),
            lead_time_days: Some(7),
        }
    );
    assert_eq!(
        serde_json::to_value(&defaults)?,
        json!({
            "unitId": box_of_100.id,
            "supplierCode": "AC-8",
            "unitPrice": "250.0000",
            "minQuantity": "100.000",
            "leadTimeDays": 7,
        })
    );

    // Beta uses the price Alpha added (Beta's currency is PHP too).
    let in_beta = purchasing::line_defaults(&s.beta, acme.id, &bolt).await?;
    assert_eq!(in_beta.unit_price, Some(d("250")));

    Ok(())
}

#[laravel::test]
async fn a_price_in_another_currency_fills_only_unit_and_code(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let mut usd = supplier_price(&s.alpha, &acme, &bolt, "4.5", "USD").await?;
    audit::transaction(async || {
        update!(usd {
            unit_id: box_of_100.id,
            supplier_code: Some("AC-8-US"),
        })
        .await
    })
    .await?;

    let defaults = purchasing::line_defaults(&s.alpha, acme.id, &bolt).await?;
    assert_eq!(defaults.unit_id, box_of_100.id);
    assert_eq!(defaults.supplier_code.as_deref(), Some("AC-8-US"));
    assert_eq!(defaults.unit_price, None);
    assert_eq!(serde_json::to_value(&defaults)?["unitPrice"], Value::Null);

    // A PHP one beside it wins.
    supplier_price(&s.beta, &acme, &bolt, "300", "PHP").await?;
    let defaults = purchasing::line_defaults(&s.alpha, acme.id, &bolt).await?;
    assert_eq!(defaults.unit_price, Some(d("300")));
    assert_eq!(defaults.unit_id, bolt.purchase_unit_id);

    Ok(())
}

#[laravel::test]
async fn without_a_supplier_price_the_purchase_unit_fills_in(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let defaults = purchasing::line_defaults(&s.alpha, acme.id, &bolt).await?;
    assert_eq!(
        defaults,
        LineDefaults {
            unit_id: bolt.purchase_unit_id,
            supplier_code: None,
            unit_price: None,
            min_quantity: None,
            lead_time_days: None,
        }
    );

    // This company's own purchase unit comes first.
    audit::transaction(async || {
        create!(app::models::CompanyProduct {
            company_id: s.alpha.id,
            product_id: bolt.id,
            unit_category_id: bolt.unit_category_id,
            purchase_unit_id: Some(box_of_100.id),
        })
        .await
    })
    .await?;
    assert_eq!(
        purchasing::line_defaults(&s.alpha, acme.id, &bolt).await?.unit_id,
        box_of_100.id
    );
    assert_eq!(
        purchasing::line_defaults(&s.beta, acme.id, &bolt).await?.unit_id,
        bolt.purchase_unit_id
    );

    Ok(())
}

#[laravel::test]
async fn the_expected_date_is_today_in_manila_plus_the_longest_lead_time(app: Application) -> laravel::Result<()> {
    // 1 am on 1 January in Manila, still 31 December in UTC.
    app.travel_to(at("2026-12-31T17:00:00Z"));
    let Setup { s, acme, bolt, .. } = setup().await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let lead = async |price: SupplierPrice, days: Option<i32>| {
        let mut price = price;
        audit::transaction(async || update!(price { lead_time_days: days }).await).await
    };
    lead(supplier_price(&s.alpha, &acme, &bolt, "1", "PHP").await?, Some(3)).await?;
    // Only a USD price: its lead time still counts.
    lead(supplier_price(&s.alpha, &acme, &nut, "1", "USD").await?, Some(10)).await?;
    supplier_price(&s.alpha, &acme, &washer, "1", "PHP").await?;

    let expected = purchasing::expected_date(&s.alpha, acme.id, &[bolt.id, nut.id, washer.id]).await?;
    assert_eq!(expected, Some("2027-01-11".parse::<Date>()?));
    let expected = purchasing::expected_date(&s.alpha, acme.id, &[bolt.id, washer.id]).await?;
    assert_eq!(expected, Some("2027-01-04".parse::<Date>()?));

    // No lead time, no lines, or another supplier: none.
    assert_eq!(purchasing::expected_date(&s.alpha, acme.id, &[washer.id]).await?, None);
    assert_eq!(purchasing::expected_date(&s.alpha, acme.id, &[]).await?, None);
    let other = supplier(&s.alpha, "Other Supply").await?;
    assert_eq!(purchasing::expected_date(&s.alpha, other.id, &[bolt.id]).await?, None);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Still to receive, Forecast and Purchased
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn still_to_receive_counts_approved_and_partially_received_pos(_app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let boxes = |quantity| po_line(&bolt, quantity, "250").in_unit(box_of_100.id);

    let approved = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![boxes("5")]).await?;
    set_po_state(&approved, PoState::Approved).await?;
    purchase_order(&s.alpha, &acme, &s.alpha_user, vec![boxes("7")]).await?; // a draft
    let waiting = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![boxes("9")]).await?;
    set_po_state(&waiting, PoState::ToApprove).await?;
    let cancelled = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![boxes("11")]).await?;
    set_po_state(&cancelled, PoState::Cancelled).await?;
    let beta = purchase_order(&s.beta, &acme, &s.beta_user, vec![boxes("13")]).await?;
    set_po_state(&beta, PoState::Approved).await?;

    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &bolt).await?.to_string(),
        "500.000"
    );

    // 3 boxes of 4 received; a line received beyond its quantity counts 0, never below.
    let partly = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![boxes("4"), po_line(&bolt, "2", "3")],
    )
    .await?;
    set_po_state(&partly, PoState::PartiallyReceived).await?;
    for mut line in PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(partly.id))
        .get()
        .await?
    {
        let received = if line.unit_id == box_of_100.id { d("3") } else { d("5") };
        audit::transaction(async || {
            update!(line {
                received_quantity: received.clone()
            })
            .await
        })
        .await?;
    }
    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &bolt).await?.to_string(),
        "600.000"
    );
    assert_eq!(
        purchasing::still_to_receive(s.beta.id, &bolt).await?.to_string(),
        "1300.000"
    );

    // A later change to the unit's factor never alters an old line.
    let mut unit = box_of_100.clone();
    update!(unit { factor: d("50") }).await?;
    assert_eq!(
        purchasing::still_to_receive(s.alpha.id, &bolt).await?.to_string(),
        "600.000"
    );

    Ok(())
}

#[laravel::test]
async fn forecast_on_the_product_page_adds_what_is_still_to_receive(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let stock = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock, "20", "2.5").await?;
    let draft = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "5", "250").in_unit(box_of_100.id)],
    )
    .await?;
    let viewer = member_in(&s.alpha, "Ivy Inventory", "ivy@purchasing.test", &["inventory_user"]).await?;
    let forecast = async |user: &User| -> String {
        let response = app.get(format!("/alpha/products/{}", bolt.id)).acting_as(user).await;
        let page = response.assert_ok().assert_inertia();
        page.prop("stock.forecast")
            .and_then(Value::as_str)
            .expect("a forecast")
            .to_owned()
    };
    assert_eq!(forecast(&viewer).await, "20.000", "a draft adds nothing");

    set_po_state(&draft, PoState::Approved).await?;
    let other = member_in(&s.alpha, "Oli Inventory", "oli@purchasing.test", &["inventory_user"]).await?;
    assert_eq!(forecast(&other).await, "520.000");

    Ok(())
}

#[laravel::test]
async fn purchased_counts_pos_approved_in_the_last_12_months(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-01-15T00:00:00Z"));
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let boxes = |quantity| po_line(&bolt, quantity, "250").in_unit(box_of_100.id);

    let old = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![boxes("1")]).await?;
    set_po_state(&old, PoState::Approved).await?;

    app.travel_to(at("2026-06-01T00:00:00Z"));
    let approved = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![boxes("5"), po_line(&bolt, "30", "3")],
    )
    .await?;
    set_po_state(&approved, PoState::Received).await?;
    purchase_order(&s.alpha, &acme, &s.alpha_user, vec![boxes("7")]).await?; // a draft
    let cancelled = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![boxes("11")]).await?;
    set_po_state(&cancelled, PoState::Approved).await?;
    set_po_state(&cancelled, PoState::Cancelled).await?;
    let beta = purchase_order(&s.beta, &acme, &s.beta_user, vec![boxes("13")]).await?;
    set_po_state(&beta, PoState::Approved).await?;

    app.travel_to(at("2027-01-10T00:00:00Z"));
    assert_eq!(purchasing::purchased(s.alpha.id, &bolt).await?.to_string(), "630.000");

    // A year and a bit after the first one: it no longer counts.
    app.travel_to(at("2027-01-20T00:00:00Z"));
    assert_eq!(purchasing::purchased(s.alpha.id, &bolt).await?.to_string(), "530.000");
    assert_eq!(purchasing::purchased(s.beta.id, &bolt).await?.to_string(), "1300.000");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Used by, in use, and the type and stock unit guard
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
async fn a_po_makes_the_product_and_the_supplier_used_by_its_company(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let manager = contact_manager_of(&s.alpha, "Cam Contacts", "cam@purchasing.test").await?;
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

    purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "2")]).await?;
    // Alpha's own POs never list Alpha.
    purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;

    assert_eq!(
        used_by(format!("/alpha/products/{}", bolt.id), "product.usedBy").await,
        ["Beta"]
    );
    assert_eq!(
        used_by(format!("/alpha/contacts/{}", acme.id), "partner.usedBy").await,
        ["Beta"]
    );

    Ok(())
}

#[laravel::test]
async fn a_unit_on_a_supplier_price_or_a_po_line_is_in_use(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let box_of_12 = create!(Unit::factory() { name: "Box of 12", factor: Decimal::from(12) }).await?;
    let admin = manager_of(&s.alpha, "Ada Admin", "ada@purchasing.test").await?;
    let in_use = async |unit: &Unit| -> bool {
        let response = app.get(format!("/alpha/units/{}", unit.id)).acting_as(&admin).await;
        let page = response.assert_ok().assert_inertia();
        page.prop("inUse").and_then(Value::as_bool).expect("inUse")
    };
    assert!(!in_use(&box_of_100).await);

    let mut price = supplier_price(&s.alpha, &acme, &bolt, "250", "PHP").await?;
    audit::transaction(async || update!(price { unit_id: box_of_100.id }).await).await?;
    purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "1", "30").in_unit(box_of_12.id)],
    )
    .await?;

    assert!(in_use(&box_of_100).await, "used by a supplier price only");
    assert!(in_use(&box_of_12).await, "used by a PO line only");
    app.delete(format!("/alpha/units/{}", box_of_12.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_invalid(&["unit"]);
    assert!(Unit::find(box_of_12.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn a_product_on_a_po_line_keeps_its_type_and_stock_unit(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let editor = manager_of(&s.alpha, "Ed Editor", "ed@purchasing.test").await?;
    purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "2")]).await?;
    let url = format!("/alpha/products/{}", bolt.id);

    app.put(&url)
        .acting_as(&editor)
        .json(edit_form(&bolt, json!({ "product_type": "service" })))
        .await
        .assert_invalid(&["product_type"]);
    app.put(&url)
        .acting_as(&editor)
        .json(edit_form(&bolt, json!({ "stock_unit_id": box_of_100.id })))
        .await
        .assert_invalid(&["stock_unit_id"]);
    let stored = Product::find_or_fail(bolt.id).await?;
    assert_eq!(stored.stock_unit_id, Unit::PCS);

    // Other fields still save.
    app.put(&url)
        .acting_as(&editor)
        .json(edit_form(&bolt, json!({ "name": "Hex bolt M8 zinc" })))
        .await
        .assert_redirect();
    assert_eq!(Product::find_or_fail(bolt.id).await?.name, "Hex bolt M8 zinc");

    Ok(())
}

#[laravel::test]
async fn the_guard_names_purchase_orders_in_its_message(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let editor = manager_of(&s.alpha, "Ed Editor", "ed@purchasing.test").await?;
    purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;

    let response = app
        .put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&editor)
        .json(edit_form(&bolt, json!({ "product_type": "service" })))
        .await;
    let body: Value = response.json();
    assert_eq!(
        body["errors"]["product_type"][0],
        "The type can't change once the product is on a purchase order."
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Permissions and approval limits
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn purchase_managers_may_approve_their_own(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = member_in(&s.alpha, "Pam Purchase", "pam@purchasing.test", &["purchase_manager"]).await?;
    let user = member_in(&s.alpha, "Pat Purchase", "pat@purchasing.test", &["purchase_user"]).await?;

    let held = access::grants(s.alpha.id, manager.id).await?;
    assert!(held.allows(Permission::PurchaseOrdersApproveOwn));
    assert!(held.allows(Permission::RequisitionsApproveOwn));
    let held = access::grants(s.alpha.id, user.id).await?;
    assert!(!held.allows(Permission::PurchaseOrdersApprove));
    assert!(!held.allows(Permission::PurchaseOrdersApproveOwn));

    assert_eq!(
        Permission::PurchaseOrdersApproveOwn.name(),
        "purchase-orders:approve-own"
    );
    assert_eq!(
        Permission::PurchaseOrdersApproveOwn.label(),
        "Approve own purchase orders"
    );
    assert_eq!(Permission::RequisitionsApproveOwn.name(), "requisitions:approve-own");
    assert_eq!(Permission::RequisitionsApproveOwn.label(), "Approve own requisitions");
    assert_eq!(Permission::RequisitionsReject.label(), "Refuse requisitions");

    Ok(())
}

/// Gives the default Purchase: User group `purchase-orders:approve` on top of what it has.
async fn users_may_approve(company: &Company) -> laravel::Result<Group> {
    let users = group(company, "purchase_user").await?;
    let mut permissions = access::permissions_given_by(company.id, &[users.id])
        .await?
        .into_iter()
        .collect::<Vec<_>>();
    permissions.push(Permission::PurchaseOrdersApprove);
    audit::transaction(async || access::set_group_permissions(&users, &permissions).await).await?;
    Ok(users)
}

/// A custom Purchase group with these permissions and limit.
async fn custom_group(
    company: &Company,
    name: &str,
    permissions: &[Permission],
    limit: Option<&str>,
) -> laravel::Result<Group> {
    audit::transaction(async || {
        let group = create!(Group {
            company_id: company.id,
            name: name,
            app: Some("purchase"),
            level: 9,
            po_approval_limit: limit.map(d),
        })
        .await?;
        access::set_group_permissions(&group, permissions).await?;
        Ok(group)
    })
    .await
}

async fn add_to(group: &Group, user: &User) -> laravel::Result<()> {
    group
        .users()
        .attach((
            user,
            joined!(GroupUser {
                company_id: group.company_id
            }),
        ))
        .await
}

async fn limit_of(company: &Company, user: &User) -> laravel::Result<Option<ApprovalLimit>> {
    access::po_approval_limit(user, company).await
}

#[laravel::test]
async fn a_limit_covers_amounts_up_to_it(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    users_may_approve(&s.alpha).await?;
    set_approval_limit(&s.alpha, "purchase_user", Some("50000")).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@purchasing.test", &["purchase_user"]).await?;

    let limit = limit_of(&s.alpha, &dana).await?.expect("may approve");
    assert_eq!(limit, ApprovalLimit::UpTo(d("50000.00")));
    assert!(limit.covers(&d("50000.00")));
    assert!(!limit.covers(&d("50000.01")));
    let (one, a, b) = (d("1"), d("16666.67"), d("16666.66"));
    assert!(limit.covers(&purchasing::totals([(&one, &a), (&one, &a), (&one, &b)]).total));
    assert!(ApprovalLimit::Unlimited.covers(&d("99999999999.99")));

    // The same through the bulk loader.
    let everyone = access::grants_by_user(s.alpha.id).await?;
    assert_eq!(
        everyone[&dana.id].po_approval_limit(),
        Some(&ApprovalLimit::UpTo(d("50000")))
    );

    // Alpha's limit doesn't follow her to Beta.
    join(&s.beta, &dana).await?;
    put_in_groups(&s.beta, &dana, &["purchase_user"]).await?;
    assert_eq!(limit_of(&s.beta, &dana).await?, None);

    Ok(())
}

#[laravel::test]
async fn the_highest_limit_among_approving_groups_counts(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    users_may_approve(&s.alpha).await?;
    set_approval_limit(&s.alpha, "purchase_user", Some("50000")).await?;
    let senior = custom_group(
        &s.alpha,
        "Senior buyers",
        &[Permission::PurchaseOrdersApprove],
        Some("200000"),
    )
    .await?;
    let open_hand = custom_group(&s.alpha, "Directors", &[Permission::PurchaseOrdersApprove], None).await?;
    let limited_only = custom_group(&s.alpha, "Clerks", &[Permission::PurchaseOrdersView], Some("900000")).await?;

    let both = member_in(&s.alpha, "Bo Both", "bo@purchasing.test", &["purchase_user"]).await?;
    add_to(&senior, &both).await?;
    assert_eq!(limit_of(&s.alpha, &both).await?, Some(ApprovalLimit::UpTo(d("200000"))));

    let director = member_in(&s.alpha, "Di Director", "di@purchasing.test", &["purchase_user"]).await?;
    add_to(&open_hand, &director).await?;
    assert_eq!(limit_of(&s.alpha, &director).await?, Some(ApprovalLimit::Unlimited));

    // A limit on a group without approve gives nothing.
    let clerk = create!(User::factory() { name: "Cy Clerk", email: "cy@purchasing.test" }).await?;
    join(&s.alpha, &clerk).await?;
    add_to(&limited_only, &clerk).await?;
    assert_eq!(limit_of(&s.alpha, &clerk).await?, None);

    // The default Purchase: Manager approves with no limit, and its implied User's limit
    // doesn't lower it.
    let manager = member_in(&s.alpha, "Max Manager", "max@purchasing.test", &["purchase_manager"]).await?;
    assert_eq!(limit_of(&s.alpha, &manager).await?, Some(ApprovalLimit::Unlimited));

    Ok(())
}

#[laravel::test]
async fn overrides_and_super_admins_on_approval_limits(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let denied = member_in(&s.alpha, "Den Denied", "den@purchasing.test", &["purchase_manager"]).await?;
    let granted = member_in(&s.alpha, "Gus Granted", "gus@purchasing.test", &["purchase_user"]).await?;
    audit::transaction(async || {
        access::set_overrides(
            &s.alpha,
            &denied,
            &BTreeMap::from([(Permission::PurchaseOrdersApprove, false)]),
        )
        .await?;
        access::set_overrides(
            &s.alpha,
            &granted,
            &BTreeMap::from([(Permission::PurchaseOrdersApprove, true)]),
        )
        .await
    })
    .await?;

    assert_eq!(limit_of(&s.alpha, &denied).await?, None, "a denying override wins");
    // Approving comes from a group, with its limit: an override alone gives none.
    assert_eq!(limit_of(&s.alpha, &granted).await?, None);

    let admin =
        create!(User::factory() { name: "Sue Super", email: "sue@purchasing.test", is_super_admin: true }).await?;
    assert_eq!(limit_of(&s.alpha, &admin).await?, Some(ApprovalLimit::Unlimited));

    Ok(())
}

#[laravel::test]
async fn a_group_limit_is_logged_on_the_group(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let users = set_approval_limit(&s.alpha, "purchase_user", Some("50000")).await?;
    set_approval_limit(&s.alpha, "purchase_user", None).await?;

    let logs = entries("group", users.id).await?;
    let changes: Vec<Value> = logs
        .iter()
        .flat_map(|log| log.changes.0.iter())
        .filter(|change| change.field == "PO approval limit")
        .map(|change| json!([change.old, change.new]))
        .collect();
    assert_eq!(
        changes,
        [json!(["No limit", "50,000.00"]), json!(["50,000.00", "No limit"])]
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Records registry
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_purchase_order_is_a_record_only_in_its_company(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    let buyer = member_in(&s.alpha, "Bea Buyer", "buyer@purchasing.test", &["purchase_user"]).await?;
    let admin = member_in(&s.alpha, "Ada Admin", "ada@purchasing.test", &[access::ADMINISTRATOR]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["purchase_manager"]).await?;

    let target = Target::find_or_404("purchase_order", order.id).await?;
    assert_eq!(target.label(), order.number);
    assert_eq!(target.record_type(), RecordType::PurchaseOrder);
    assert_eq!(target.url(&s.alpha), format!("/alpha/purchase-orders/{}", order.id));
    assert_eq!(RecordType::from_key("purchase_order"), Some(RecordType::PurchaseOrder));
    assert_eq!(RecordType::PurchaseOrder.noun(), "purchase order");

    assert!(target.can_view(&buyer, &s.alpha).await?);
    assert!(
        !target.can_view(&admin, &s.alpha).await?,
        "Administrator has no purchase-orders:view"
    );
    assert!(
        !target.can_view(&s.beta_user, &s.beta).await?,
        "never from another company"
    );

    let viewers: Vec<String> = records::viewers(&s.alpha, &target)
        .await?
        .into_iter()
        .map(|user| user.name)
        .collect();
    assert_eq!(viewers, ["Bea Buyer"]);
    assert!(records::viewers(&s.beta, &target).await?.is_empty());

    // A note on it from Beta: 404, its existence stays hidden.
    app.post("/beta/notes")
        .acting_as(&s.beta_user)
        .json(json!({ "type": "purchase_order", "id": order.id, "body": "Hello" }))
        .await
        .assert_not_found();
    app.post("/alpha/notes")
        .acting_as(&admin)
        .json(json!({ "type": "purchase_order", "id": order.id, "body": "Hello" }))
        .await
        .assert_forbidden();

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History and the Audit log
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn po_writes_leave_history_on_the_po(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let Setup {
        s,
        acme,
        bolt,
        box_of_100,
    } = setup().await?;
    let order = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "5", "250").in_unit(box_of_100.id)],
    )
    .await?;

    let created = AuditLog::query()
        .filter(AuditLog::subject_type.eq(PurchaseOrder::RECORD_TYPE) & AuditLog::subject_id.eq(order.id))
        .order_by(AuditLog::id)
        .get()
        .await?;
    let kinds: Vec<(&str, &str, &str)> = created
        .iter()
        .map(|log| (log.record_type.as_str(), log.event.as_str(), log.record_label.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("purchase_order", "created", "PO2600001"),
            ("purchase_order_line", "created", "Hex bolt M8"),
        ]
    );
    assert!(created.iter().all(|log| log.company_id == Some(s.alpha.id)));
    let line = &created[1].changes.0;
    let field = |name: &str| {
        line.iter()
            .find(|change| change.field == name)
            .and_then(|c| c.new.clone())
    };
    assert_eq!(field("Product").as_deref(), Some("Hex bolt M8"));
    assert_eq!(field("Quantity").as_deref(), Some("5 Box of 100"));
    assert_eq!(field("Unit price").as_deref(), Some("250.00"));
    let po = &created[0].changes.0;
    let field = |name: &str| {
        po.iter()
            .find(|change| change.field == name)
            .and_then(|c| c.new.clone())
    };
    assert_eq!(field("Supplier").as_deref(), Some("Acme Supply"));
    assert_eq!(field("State").as_deref(), Some("Draft"));
    assert_eq!(field("Total").as_deref(), Some("1,250.00"));

    let waiting = set_po_state(&order, PoState::ToApprove).await?;
    let approved = set_po_state(&waiting, PoState::Approved).await?;
    let mut cancelled = approved.clone();
    audit::transaction(async || {
        update!(cancelled {
            state: PoState::Cancelled,
            cancelled_at: Some(laravel::now().timestamp()),
            cancel_reason: Some("Supplier out of stock"),
        })
        .await
    })
    .await?;
    let events: Vec<String> = entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await?
        .into_iter()
        .map(|log| log.event)
        .collect();
    assert_eq!(
        events,
        ["created", "po.approval_requested", "po.approved", "po.cancelled"]
    );
    let last = entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await?
        .pop()
        .expect("an entry");
    let reason = last
        .changes
        .0
        .iter()
        .find(|change| change.field == "Reason")
        .expect("a reason");
    assert_eq!(reason.new.as_deref(), Some("Supplier out of stock"));

    Ok(())
}

fn record_types_of(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| row["recordType"].as_str().map(str::to_owned))
        .collect()
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

fn no_filters() -> AuditFilters {
    serde_json::from_value(json!({})).expect("filters")
}

#[laravel::test]
async fn the_audit_log_shows_po_entries_only_with_purchase_orders_view(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    let admin = member_in(&s.alpha, "Ada Admin", "ada@purchasing.test", &[access::ADMINISTRATOR]).await?;
    let buyer_admin = member_in(
        &s.alpha,
        "Bob Buyer",
        "bob@purchasing.test",
        &[access::ADMINISTRATOR, "purchase_user"],
    )
    .await?;

    let response = app.get("/alpha/settings/audit").acting_as(&admin).await;
    let page = response.assert_ok().assert_inertia();
    let rows = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows");
    let kinds = record_types_of(&rows);
    assert!(
        !kinds.iter().any(|kind| kind.starts_with("purchase_order")),
        "{kinds:?}"
    );
    assert!(
        !strings(page.prop("events"))
            .iter()
            .any(|event| event.starts_with("po."))
    );
    assert!(
        !strings(page.prop("recordTypes"))
            .iter()
            .any(|kind| kind.starts_with("purchase_order"))
    );
    let response = app
        .get("/alpha/settings/audit?record_type=purchase_order_line")
        .acting_as(&admin)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("entries.data").and_then(Value::as_array).map(Vec::len),
        Some(0)
    );

    let visible = Visible::to(&admin, &s.alpha).await?;
    assert!(!visible.purchase_orders);
    let sheet = audit_exports::sheet(&s.alpha, &no_filters(), visible).await?;
    assert!(!sheet.rows.is_empty());
    assert!(
        !format!("{:?}", sheet.rows).contains("Purchase order"),
        "the export leaves them out too"
    );

    let response = app.get("/alpha/settings/audit").acting_as(&buyer_admin).await;
    let page = response.assert_ok().assert_inertia();
    let rows = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows");
    let kinds = record_types_of(&rows);
    assert!(kinds.contains(&"purchase_order".to_owned()), "{kinds:?}");
    assert!(kinds.contains(&"purchase_order_line".to_owned()), "{kinds:?}");
    assert!(strings(page.prop("events")).contains(&"po.approved".to_owned()));
    let visible = Visible::to(&buyer_admin, &s.alpha).await?;
    let sheet = audit_exports::sheet(&s.alpha, &no_filters(), visible).await?;
    assert!(format!("{:?}", sheet.rows).contains("Purchase order"));

    Ok(())
}

#[laravel::test]
async fn supplier_price_entries_are_shared_and_need_suppliers_view(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let gamma = gamma().await?;
    // Edited from Beta (the request's company), owned by Alpha.
    laravel::context::add_hidden("company_id", s.beta.id);
    let mut price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    audit::transaction(async || update!(price { price: d("13.75") }).await).await?;

    let logs = entries(SupplierPrice::RECORD_TYPE, price.id).await?;
    assert_eq!(logs.len(), 2, "one entry per save");
    assert!(logs.iter().all(|log| log.company_id == Some(s.beta.id)));
    assert!(logs.iter().all(|log| log.owner_company_id == Some(s.alpha.id)));
    assert!(
        logs.iter()
            .all(|log| log.subject_type == "product" && log.subject_id == bolt.id)
    );
    let change = &logs[1].changes.0[0];
    assert_eq!(change.field, "Price");
    assert_eq!(
        (change.old.as_deref(), change.new.as_deref()),
        (Some("PHP 12.50"), Some("PHP 13.75"))
    );

    // In Alpha's (owner) and Beta's (editor) Audit logs, with suppliers:view; never in Gamma's.
    let alpha_buyer = member_in(
        &s.alpha,
        "Al Buyer",
        "al@purchasing.test",
        &[access::ADMINISTRATOR, "purchase_user"],
    )
    .await?;
    let beta_buyer = member_in(
        &s.beta,
        "Be Buyer",
        "be@purchasing.test",
        &[access::ADMINISTRATOR, "purchase_user"],
    )
    .await?;
    let gamma_buyer = member_in(
        &gamma,
        "Ga Buyer",
        "ga@purchasing.test",
        &[access::ADMINISTRATOR, "purchase_user"],
    )
    .await?;
    let alpha_admin = member_in(
        &s.alpha,
        "Al Admin",
        "aladmin@purchasing.test",
        &[access::ADMINISTRATOR],
    )
    .await?;
    let count = async |user: &User, code: &str| -> usize {
        let response = app
            .get(format!("/{code}/settings/audit?record_type=supplier_price"))
            .acting_as(user)
            .await;
        let page = response.assert_ok().assert_inertia();
        page.prop("entries.data").and_then(Value::as_array).map_or(0, Vec::len)
    };
    assert_eq!(count(&alpha_buyer, "alpha").await, 2);
    assert_eq!(count(&beta_buyer, "beta").await, 2);
    assert_eq!(count(&gamma_buyer, "gamma").await, 0);
    assert_eq!(count(&alpha_admin, "alpha").await, 0, "no suppliers:view");

    // On the product's History in every company, only with suppliers:view.
    let gamma_viewer = member_in(&gamma, "Gi Viewer", "gi@purchasing.test", &["viewer"]).await?;
    let gamma_stock = member_in(&gamma, "Gu Stock", "gu@purchasing.test", &["inventory_user"]).await?;
    let shown = |history: Vec<Value>| record_types_of(&history).contains(&SupplierPrice::RECORD_TYPE.to_owned());
    assert!(shown(
        page_history(&app, &gamma_viewer, format!("/gamma/products/{}", bolt.id)).await
    ));
    assert!(!shown(
        page_history(&app, &gamma_stock, format!("/gamma/products/{}", bolt.id)).await
    ));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Dev seeder
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_dev_seeder_adds_supplier_prices_and_draft_pos(app: Application) -> laravel::Result<()> {
    let _disk = laravel::storage::fake("local")?;
    app.seed(app::seeders::database).await;

    let stocked = Product::query()
        .filter(Product::product_type.eq(app::models::ProductType::Stocked) & Product::active.eq(true))
        .count()
        .await?;
    let prices = SupplierPrice::query().get().await?;
    let priced: std::collections::BTreeSet<i64> = prices.iter().map(|price| price.product_id).collect();
    assert!(
        priced.len() as u64 * 4 > stocked * 3,
        "most Stocked products, got {} of {stocked}",
        priced.len()
    );
    assert!(prices.iter().any(|price| price.currency == "USD"));
    assert!(
        prices.iter().filter(|price| price.currency == "USD").count() < 10,
        "a few in USD"
    );
    for price in &prices {
        assert!(price.price >= Decimal::default());
        assert!(price.price.fractional_digit_count() <= 4);
    }

    let alpha = Company::query()
        .filter(Company::code.eq("alpha"))
        .first_or_fail()
        .await?;
    let beta = Company::query()
        .filter(Company::code.eq("beta"))
        .first_or_fail()
        .await?;
    // Alpha's six by dana in each approval state (slice 2: two drafts, one waiting, one approved,
    // one refused back to draft, one cancelled), then Sprint 15's receiving examples (partially
    // received, received, closed with No backorder, approved and late); Beta's three drafts and
    // one partially received.
    let alpha_states = [
        PoState::Draft,
        PoState::Draft,
        PoState::ToApprove,
        PoState::Approved,
        PoState::Draft,
        PoState::Cancelled,
        PoState::PartiallyReceived,
        PoState::Received,
        PoState::Received,
        PoState::Approved,
    ];
    let beta_states = [
        PoState::Draft,
        PoState::Draft,
        PoState::Draft,
        PoState::PartiallyReceived,
    ];
    for (company, states) in [(&alpha, &alpha_states[..]), (&beta, &beta_states[..])] {
        let orders = PurchaseOrder::query()
            .filter(PurchaseOrder::company_id.eq(company.id))
            .order_by(PurchaseOrder::id)
            .get()
            .await?;
        let seeded: Vec<PoState> = orders.iter().map(|order| order.state).collect();
        assert_eq!(seeded, states, "{}", company.name);
        assert!(orders[0].number.starts_with("PO") && orders[0].number.ends_with("00001"));
        for order in &orders {
            let lines = order.lines().get().await?;
            assert!(lines.len() >= 2);
            let sum = lines
                .iter()
                .fold(Decimal::default(), |sum, line| &sum + &line.line_total);
            assert_eq!(sum, order.total, "{}", order.number);
            for line in &lines {
                assert_eq!(
                    line.line_total,
                    purchasing::line_total(&line.quantity, &line.unit_price)
                );
            }
        }
    }

    Ok(())
}
