//! Sprint 15 slice 2, the receiving engine's edges (tester): rounding half up from the PO line's
//! unit to the stock unit, the tolerance cut to 3 decimals in other units, received quantities
//! that outgrow `NUMERIC(14,3)`, a refused receive giving its RCPT number back, History without
//! noise, archived products, the same product on two lines, 200 lines, and the seeded examples.

use std::collections::BTreeMap;

use crate::support::{
    TwoCompanies, approved_po, entries, main_location, po_line, po_lines, product, receive, receive_po, supplier,
    two_companies,
};
use app::audit::{self, FieldChange};
use app::models::{
    AuditLog, Company, CompanyProduct, Partner, PoState, Product, ProductType, PurchaseOrder, PurchaseOrderLine,
    Receipt, ReceiptLine, StockMove, Unit, UnitCategory,
};
use app::numbering;
use app::receiving::{self, ReceiveInput};
use app::seeders;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::storage;
use laravel::testing::prelude::*;
use laravel::validation::InvalidInput;

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

fn refusals<T: std::fmt::Debug>(result: laravel::Result<T>) -> Vec<(String, String)> {
    let error = result.expect_err("refused");
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("not a validation error: {error:#}"));
    invalid
        .errors()
        .iter()
        .flat_map(|(field, messages)| messages.iter().map(|message| (field.clone(), message.clone())))
        .collect()
}

fn refusal<T: std::fmt::Debug>(result: laravel::Result<T>) -> (String, String) {
    refusals(result).remove(0)
}

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old: old.map(str::to_owned),
        new: new.map(str::to_owned),
    }
}

struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    audit::act_as(&s.alpha_user);
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    Ok(Setup { s, acme, bolt })
}

/// A product counted in kg.
async fn flour(owner: &Company) -> laravel::Result<Product> {
    create!(Product::factory() {
        name: "Flour",
        sku: "FLOUR",
        owner_company: owner,
        unit_category_id: UnitCategory::WEIGHT,
        stock_unit_id: Unit::KG,
        purchase_unit_id: Unit::KG,
    })
    .await
}

async fn gram() -> laravel::Result<Unit> {
    create!(Unit::factory() {
        name: "g",
        unit_category_id: UnitCategory::WEIGHT,
        factor: d("0.001"),
    })
    .await
}

async fn service(owner: &Company) -> laravel::Result<Product> {
    let mut service = product(owner, "Installation", "SVC-1").await?;
    audit::transaction(async || {
        update!(service {
            product_type: ProductType::Service
        })
        .await
    })
    .await?;
    Ok(service)
}

async fn set_tolerance(company: &Company, percent: &str) -> laravel::Result<()> {
    // Fresh from the database: a stale copy would see "0" as no change.
    let mut company = Company::find_or_fail(company.id).await?;
    let percent = d(percent);
    audit::transaction(async || {
        update!(company {
            receipt_tolerance: percent.clone()
        })
        .await?;
        Ok(())
    })
    .await
}

async fn reload(order: &PurchaseOrder) -> PurchaseOrder {
    PurchaseOrder::find_or_fail(order.id).await.expect("the PO")
}

async fn on_hand(company: &Company, product: &Product) -> String {
    app::stock::totals(company.id, product.id)
        .await
        .expect("totals")
        .0
        .normalized()
        .to_string()
}

async fn receipt_lines(receipt: &Receipt) -> Vec<ReceiptLine> {
    ReceiptLine::query()
        .filter(ReceiptLine::receipt_id.eq(receipt.id))
        .order_by(ReceiptLine::id)
        .get()
        .await
        .expect("receipt lines")
}

async fn named_entries(order: &PurchaseOrder, event: &str) -> Vec<AuditLog> {
    entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await
        .expect("entries")
        .into_iter()
        .filter(|entry| entry.event == event)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Units and cost: half up, from the PO line's saved factor
// ---------------------------------------------------------------------------------------------

/// 1.0004 a Box of 8 is 0.12505 a pcs: half up gives 0.1251 (half-even would give 0.1250).
#[laravel::test]
async fn the_cost_per_stock_unit_rounds_half_up_to_4_decimals(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let box_of_8 = create!(Unit::factory() { name: "Box of 8", factor: Decimal::from(8) }).await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "1", "1.0004").in_unit(box_of_8.id)],
    )
    .await?;

    let receipt = receive_po(&s.alpha, &order, &["1"]).await?;

    let line = receipt_lines(&receipt).await.remove(0);
    assert_eq!(line.unit_cost.map(|c| c.to_string()).as_deref(), Some("0.1251"));
    assert_eq!(line.stock_quantity.map(|q| q.to_string()).as_deref(), Some("8.000"));
    let settings = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("settings");
    assert_eq!(settings.average_cost.with_scale(4).to_string(), "0.1251");
    Ok(())
}

/// 2.5 g is 0.0025 kg: half up gives 0.003 kg (half-even would give 0.002); 0.5 g is 0.001 kg,
/// not refused as too little.
#[laravel::test]
async fn the_stock_quantity_rounds_half_up_to_3_decimals(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, .. } = setup().await?;
    let flour = flour(&s.alpha).await?;
    let gram = gram().await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&flour, "100", "0.01").in_unit(gram.id)],
    )
    .await?;

    let receipt = receive_po(&s.alpha, &order, &["2.5"]).await?;
    let line = receipt_lines(&receipt).await.remove(0);
    assert_eq!(line.stock_quantity.map(|q| q.to_string()).as_deref(), Some("0.003"));
    // 0.01 a gram is 10 a kg.
    assert_eq!(line.unit_cost.map(|c| c.to_string()).as_deref(), Some("10.0000"));

    let receipt = receive_po(&s.alpha, &order, &["0.5"]).await?;
    let line = receipt_lines(&receipt).await.remove(0);
    assert_eq!(line.stock_quantity.map(|q| q.to_string()).as_deref(), Some("0.001"));
    assert_eq!(on_hand(&s.alpha, &flour).await, "0.004");
    assert_eq!(po_lines(&order).await?[0].received_quantity, d("3"));
    Ok(())
}

/// A unit's factor changed after ordering doesn't move the receipt: it uses the PO line's saved
/// factor, for the quantity and the cost.
#[laravel::test]
async fn a_unit_factor_changed_after_ordering_is_ignored(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let mut box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "5", "250").in_unit(box_of_100.id)],
    )
    .await?;
    audit::transaction(async || {
        update!(box_of_100 {
            factor: Decimal::from(50)
        })
        .await?;
        Ok(())
    })
    .await?;

    let receipt = receive_po(&s.alpha, &order, &["5"]).await?;
    let line = receipt_lines(&receipt).await.remove(0);
    assert_eq!(line.unit_factor.normalized(), d("100"));
    assert_eq!(
        line.stock_quantity.map(|q| q.normalized().to_string()).as_deref(),
        Some("500")
    );
    assert_eq!(line.unit_cost.map(|c| c.to_string()).as_deref(), Some("2.5000"));
    assert_eq!(on_hand(&s.alpha, &bolt).await, "500");
    Ok(())
}

/// A price per gram too large to store per kg is refused on its line, with nothing written.
#[laravel::test]
async fn a_cost_per_stock_unit_too_large_to_store_is_refused(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, .. } = setup().await?;
    let flour = flour(&s.alpha).await?;
    let gram = gram().await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&flour, "1", "10000000").in_unit(gram.id)],
    )
    .await?;

    assert_eq!(
        refusal(receive_po(&s.alpha, &order, &["1"]).await),
        (
            "lines.0.quantity".to_owned(),
            "The cost per kg is too large to store.".to_owned()
        )
    );
    assert_eq!(Receipt::query().count().await?, 0);
    assert_eq!(StockMove::query().count().await?, 0);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The tolerance in other units, cut to 3 decimals
// ---------------------------------------------------------------------------------------------

/// 0.333 kg + 1.5% is 0.337995 kg, cut (not rounded) to 0.337.
#[laravel::test]
async fn the_cap_is_cut_to_3_decimals_not_rounded(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, .. } = setup().await?;
    set_tolerance(&s.alpha, "1.5").await?;
    let flour = flour(&s.alpha).await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&flour, "0.333", "3")]).await?;

    assert_eq!(
        refusal(receive_po(&s.alpha, &order, &["0.338"]).await),
        (
            "lines.0.quantity".to_owned(),
            "At most 0.337 kg can be received (0.333 kg ordered + 1.5%).".to_owned()
        )
    );
    receive_po(&s.alpha, &order, &["0.337"]).await?;
    assert_eq!(reload(&order).await.state, PoState::Received);
    Ok(())
}

/// The cap is in the PO line's unit: 500 g + 2% is 510 g, over two receipts.
#[laravel::test]
async fn the_cap_is_in_the_po_lines_unit(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    set_tolerance(&s.alpha, "2").await?;
    let flour = flour(&s.alpha).await?;
    let gram = gram().await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&flour, "500", "0.01").in_unit(gram.id),
            po_line(&bolt, "1", "1"),
        ],
    )
    .await?;

    receive_po(&s.alpha, &order, &["300", ""]).await?;
    assert_eq!(
        refusal(receive_po(&s.alpha, &order, &["210.001", ""]).await),
        (
            "lines.0.quantity".to_owned(),
            "At most 510 g can be received (500 g ordered + 2%); 300 g already received.".to_owned()
        )
    );
    receive_po(&s.alpha, &order, &["210", ""]).await?;
    assert_eq!(po_lines(&order).await?[0].received_quantity, d("510"));
    assert_eq!(on_hand(&s.alpha, &flour).await, "0.51");
    // Still waiting for the bolt.
    assert_eq!(reload(&order).await.state, PoState::PartiallyReceived);
    Ok(())
}

/// The tolerance is read fresh: lowering it between receipts lowers the cap.
#[laravel::test]
async fn the_tolerance_is_read_at_each_receipt(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    set_tolerance(&s.alpha, "50").await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "10", "1"), po_line(&washer, "1", "1")],
    )
    .await?;
    receive_po(&s.alpha, &order, &["12", ""]).await?;

    set_tolerance(&s.alpha, "0").await?;
    assert_eq!(
        refusal(receive_po(&s.alpha, &order, &["1", ""]).await).1,
        "At most 10 pcs can be received (10 pcs ordered); 12 pcs already received."
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Received quantities that outgrow NUMERIC(14,3)
// ---------------------------------------------------------------------------------------------

/// A Service line has no stock engine to stop it: at 100% tolerance, two receipts of just under
/// 10^11 reach about 2×10^11 on `purchase_order_lines.received_quantity`, which only holds 11
/// digits. It is a field error on the line, not a database error (found by the slice 2 tests,
/// fixed in `check_lines`).
#[laravel::test]
async fn a_service_lines_received_total_too_large_to_store_is_refused(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, .. } = setup().await?;
    set_tolerance(&s.alpha, "100").await?;
    let installation = service(&s.alpha).await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&installation, "99999999999.999", "0")],
    )
    .await?;
    receive_po(&s.alpha, &order, &["99999999999"]).await?;
    assert_eq!(reload(&order).await.state, PoState::PartiallyReceived);

    assert_eq!(
        refusal(receive_po(&s.alpha, &order, &["99999999999"]).await),
        ("lines.0.quantity".to_owned(), "The quantity is too large.".to_owned())
    );
    assert_eq!(po_lines(&order).await?[0].received_quantity, d("99999999999"));
    assert_eq!(Receipt::query().count().await?, 1);
    Ok(())
}

/// The same for a stocked line in grams: the stock in kg stays small, so the engine passes it,
/// but the line's received total in grams outgrows its column.
#[laravel::test]
async fn a_stocked_lines_received_total_too_large_to_store_is_refused(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, .. } = setup().await?;
    set_tolerance(&s.alpha, "100").await?;
    let flour = flour(&s.alpha).await?;
    let gram = gram().await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&flour, "99999999999.999", "0").in_unit(gram.id)],
    )
    .await?;
    receive_po(&s.alpha, &order, &["99999999999"]).await?;

    assert_eq!(
        refusal(receive_po(&s.alpha, &order, &["99999999999"]).await),
        ("lines.0.quantity".to_owned(), "The quantity is too large.".to_owned())
    );
    assert_eq!(on_hand(&s.alpha, &flour).await, "99999999.999");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Numbers and failures
// ---------------------------------------------------------------------------------------------

/// A receive the stock engine refuses after the RCPT number was taken gives the number back, and
/// writes no receipt, move, received quantity, state or History.
#[laravel::test]
async fn a_receive_refused_by_the_stock_engine_gives_its_number_back(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-01T00:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    let Setup { s, acme, bolt } = setup().await?;
    let stock = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock, "99999999000", "1").await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "2000", "1")]).await?;
    let moves = StockMove::query().count().await?;

    assert_eq!(
        refusal(receive_po(&s.alpha, &order, &["1000"]).await),
        (
            "lines".to_owned(),
            "That would be more pcs than can be stored at WH/Stock.".to_owned()
        )
    );
    assert_eq!(Receipt::query().count().await?, 0);
    assert_eq!(StockMove::query().count().await?, moves);
    assert!(po_lines(&order).await?[0].received_quantity.is_zero());
    assert_eq!(reload(&order).await.state, PoState::Approved);
    assert!(named_entries(&order, "po.received").await.is_empty());
    assert_eq!(
        numbering::peek_document(&s.alpha, Receipt::NUMBER_CODE).await?,
        "RCPT2600001"
    );

    assert_eq!(receive_po(&s.alpha, &order, &["999"]).await?.number, "RCPT2600001");
    Ok(())
}

/// Refusals before the number is taken (a line error) take no number either.
#[laravel::test]
async fn a_refused_line_takes_no_number(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-01T00:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    assert_eq!(
        refusal(receive_po(&s.alpha, &order, &["11"]).await).0,
        "lines.0.quantity"
    );
    assert_eq!(receive_po(&s.alpha, &order, &["10"]).await?.number, "RCPT2600001");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History without noise
// ---------------------------------------------------------------------------------------------

/// A second partial receipt that leaves the state as it was, without a reference (or with a blank
/// one): only Receipt, Location and Lines received; no State or Reference noise, no notes, no
/// prices.
#[laravel::test]
async fn a_second_partial_receipt_logs_no_state_or_reference(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "12.34")]).await?;
    let line = po_lines(&order).await?.remove(0);
    let stock = main_location(&s.alpha).await?;
    receive_po(&s.alpha, &order, &["2"]).await?;

    let second = receiving::receive(
        &s.alpha,
        order.id,
        ReceiveInput {
            location_id: stock.id,
            supplier_reference: Some("   ".to_owned()),
            notes: Some("Secret remark".to_owned()),
            lines: vec![(line.id, d("3"))],
        },
    )
    .await?;
    assert_eq!(second.supplier_reference, None);

    let logged = named_entries(&order, "po.received").await;
    assert_eq!(logged.len(), 2);
    assert_eq!(
        logged[1].changes.0,
        vec![
            change("Receipt", None, Some(&second.number)),
            change("Location", None, Some("WH/Stock")),
            change("Lines received", None, Some("Hex bolt M8: 3 pcs")),
        ]
    );
    let text = format!("{:?}", logged[1].changes.0);
    assert!(!text.contains("Secret") && !text.contains("12.34"), "{text}");
    Ok(())
}

/// No backorder lists only what is short, in each line's unit; a line received over its ordered
/// quantity isn't listed.
#[laravel::test]
async fn no_backorder_lists_only_the_short_lines(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    set_tolerance(&s.alpha, "10").await?;
    let flour = flour(&s.alpha).await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&bolt, "10", "1"),
            po_line(&flour, "2.5", "3"),
            po_line(&washer, "4", "1"),
        ],
    )
    .await?;
    receive_po(&s.alpha, &order, &["11", "1.25", ""]).await?;

    receiving::close_backorder(&s.alpha, order.id).await?;
    let logged = named_entries(&order, "po.closed").await;
    assert_eq!(
        logged[0].changes.0,
        vec![
            change("State", Some("Partially received"), Some("Received")),
            change("Not received", None, Some("Flour: 1.25 kg; Washer M8: 4 pcs")),
        ]
    );
    // The received lines keep their totals.
    let received: Vec<Decimal> = po_lines(&order)
        .await?
        .into_iter()
        .map(|line| line.received_quantity.normalized())
        .collect();
    assert_eq!(received, vec![d("11"), d("1.25"), d("0")]);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Lines
// ---------------------------------------------------------------------------------------------

/// The same product on two lines goes in as two moves at their own costs, in one engine call.
#[laravel::test]
async fn the_same_product_on_two_lines_averages_both(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "10", "10"), po_line(&bolt, "10", "12")],
    )
    .await?;

    let receipt = receive_po(&s.alpha, &order, &["10", "10"]).await?;

    assert_eq!(receipt_lines(&receipt).await.len(), 2);
    assert_eq!(on_hand(&s.alpha, &bolt).await, "20");
    let settings = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("settings");
    assert_eq!(settings.average_cost.with_scale(4).to_string(), "11.0000");
    assert_eq!(reload(&order).await.state, PoState::Received);
    Ok(())
}

/// The engine accepts archived products for POs: a PO line whose product was archived after
/// approval is still received.
#[laravel::test]
async fn an_archived_product_on_an_approved_po_is_still_received(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    let mut archived = bolt.clone();
    audit::transaction(async || {
        update!(archived { active: false }).await?;
        Ok(())
    })
    .await?;

    receive_po(&s.alpha, &order, &["10"]).await?;
    assert_eq!(on_hand(&s.alpha, &bolt).await, "10");
    Ok(())
}

/// A PO of 200 lines (the most a PO has) is received in one receipt.
#[laravel::test]
async fn a_po_of_200_lines_is_received_at_once(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let lines = (0..PurchaseOrder::MAX_LINES)
        .map(|_| po_line(&bolt, "1", "1"))
        .collect();
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, lines).await?;
    let quantities = vec!["1"; PurchaseOrder::MAX_LINES];

    let receipt = receive_po(&s.alpha, &order, &quantities).await?;

    assert_eq!(receipt_lines(&receipt).await.len(), PurchaseOrder::MAX_LINES);
    assert_eq!(on_hand(&s.alpha, &bolt).await, PurchaseOrder::MAX_LINES.to_string());
    assert_eq!(reload(&order).await.state, PoState::Received);
    Ok(())
}

/// Every line error comes back at once, each on its own field, across kinds.
#[laravel::test]
async fn every_line_error_comes_back_at_once(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let nut = product(&s.alpha, "Nut M8", "NUT-M8").await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&bolt, "10", "1"),
            po_line(&washer, "10", "1"),
            po_line(&nut, "10", "1"),
        ],
    )
    .await?;
    let lines = po_lines(&order).await?;
    let stock = main_location(&s.alpha).await?.id;

    let errors = refusals(
        receiving::receive(
            &s.alpha,
            order.id,
            ReceiveInput {
                location_id: stock,
                supplier_reference: None,
                notes: None,
                lines: vec![
                    (lines[0].id, d("-1")),
                    (lines[1].id, d("11")),
                    (lines[2].id, d("1.0001")),
                ],
            },
        )
        .await,
    );
    let fields: Vec<&str> = errors.iter().map(|(field, _)| field.as_str()).collect();
    assert_eq!(fields, vec!["lines.0.quantity", "lines.1.quantity", "lines.2.quantity"]);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The seeded examples
// ---------------------------------------------------------------------------------------------

/// The dev seeder's receiving examples agree with themselves: each PO line's received quantity is
/// the sum of its receipt lines, each receipt line's move carries its stock quantity, cost and
/// source, states follow the quantities, numbers run per company, and each receipt has one
/// `po.received` entry by its receiver.
#[laravel::test]
async fn the_seeded_receipts_agree_with_their_pos_and_moves(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    app.travel_to("2026-06-01T00:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    app.seed(seeders::database).await;

    let company =
        |code: &'static str| async move { Company::query().filter(Company::code.eq(code)).first_or_fail().await };
    let alpha = company("alpha").await?;
    let beta = company("beta").await?;
    assert_eq!(alpha.receipt_tolerance.normalized(), d("2"));
    assert!(beta.receipt_tolerance.is_zero());

    let receipts = Receipt::query().order_by(Receipt::id).get().await?;
    let numbers = |company: &Company| -> Vec<String> {
        receipts
            .iter()
            .filter(|receipt| receipt.company_id == company.id)
            .map(|receipt| receipt.number.clone())
            .collect()
    };
    let expected = |count: usize| -> Vec<String> { (1..=count).map(|n| format!("RCPT26{n:05}")).collect() };
    let alpha_numbers = numbers(&alpha);
    assert_eq!(alpha_numbers.len(), 4, "{alpha_numbers:?}");
    assert_eq!(alpha_numbers, expected(4));
    assert_eq!(numbers(&beta), expected(1));

    // Received quantities are the sums of the receipt lines; moves match the receipt lines.
    let receipt_lines = ReceiptLine::query().get().await?;
    let mut sums: BTreeMap<i64, Decimal> = BTreeMap::new();
    for line in &receipt_lines {
        *sums.entry(line.purchase_order_line_id).or_default() += &line.quantity;
        let receipt = receipts.iter().find(|r| r.id == line.receipt_id).expect("its receipt");
        let moved = StockMove::find_or_fail(line.stock_move_id.expect("seeded lines are stocked")).await?;
        assert_eq!(
            moved.quantity.normalized(),
            line.stock_quantity.clone().expect("stocked").normalized()
        );
        assert_eq!(
            moved.unit_cost.normalized(),
            line.unit_cost.clone().expect("a cost").normalized()
        );
        assert_eq!(
            (moved.source_type.as_deref(), moved.source_id),
            (Some(Receipt::SOURCE_TYPE), Some(receipt.id))
        );
        assert_eq!(moved.to_location_id, Some(receipt.location_id));
        assert_eq!(moved.user_id, receipt.received_by);
        assert!(receipt.received_by.is_some());
        let po_line = PurchaseOrderLine::find_or_fail(line.purchase_order_line_id).await?;
        assert_eq!(po_line.product_id, line.product_id);
        assert_eq!(po_line.unit_id, line.unit_id);
        let product = Product::find_or_fail(line.product_id).await?;
        let stock_unit = Unit::find_or_fail(product.stock_unit_id).await?;
        assert_eq!(
            line.unit_cost.clone().map(|c| c.normalized()),
            Some(
                app::purchasing::cost_per_stock_unit(&po_line.unit_price, &po_line.unit_factor, &stock_unit.factor)
                    .normalized()
            )
        );
    }

    let orders = PurchaseOrder::query()
        .filter(PurchaseOrder::state.is_in([PoState::PartiallyReceived, PoState::Received]))
        .get()
        .await?;
    let mut states: Vec<(i64, PoState, bool)> = Vec::new();
    for order in &orders {
        let lines = po_lines(order).await?;
        for line in &lines {
            assert_eq!(
                line.received_quantity.normalized(),
                sums.get(&line.id).cloned().unwrap_or_default().normalized(),
                "{} line {}",
                order.number,
                line.id
            );
        }
        let complete = lines.iter().all(|line| line.received_quantity >= line.quantity);
        match order.state {
            PoState::PartiallyReceived => assert!(!complete && order.closed_at.is_none(), "{}", order.number),
            _ => assert!(complete || order.closed_at.is_some(), "{}", order.number),
        }
        states.push((order.company_id, order.state, order.closed_at.is_some()));
        let receipts_of = receipts.iter().filter(|r| r.purchase_order_id == order.id).count();
        assert_eq!(
            named_entries(order, "po.received").await.len(),
            receipts_of,
            "{}",
            order.number
        );
    }
    let alpha_states: Vec<(PoState, bool)> = states
        .iter()
        .filter(|(company, ..)| *company == alpha.id)
        .map(|(_, state, closed)| (*state, *closed))
        .collect();
    assert!(alpha_states.contains(&(PoState::PartiallyReceived, false)));
    assert!(alpha_states.contains(&(PoState::Received, false)));
    assert!(alpha_states.contains(&(PoState::Received, true)));
    let po_closed = AuditLog::query()
        .filter(AuditLog::event.eq("po.closed"))
        .count()
        .await?;
    assert_eq!(po_closed, 1);

    // The late example: approved, nothing received, expected before today.
    let today = numbering::company_today(&alpha);
    let late = PurchaseOrder::query()
        .filter(PurchaseOrder::company_id.eq(alpha.id) & PurchaseOrder::state.eq(PoState::Approved))
        .get()
        .await?
        .into_iter()
        .filter(|order| order.expected_date.is_some_and(|date| date < today))
        .count();
    assert!(late >= 1);
    Ok(())
}
