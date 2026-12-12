//! Sprint 15 slice 2, the receiving engine: `receiving::receive` and `receiving::close_backorder`.
//! Quantities, units and cost, the over-receipt tolerance, states, lines and locations refused,
//! company isolation, numbers, history and Forecast.

use crate::support::{
    TwoCompanies, approved_po, entries, location, main_location, main_warehouse, po_line, po_lines, product,
    purchase_order, put_in_groups, receive_po, set_po_state, supplier, two_companies,
};
use app::audit::{self, FieldChange};
use app::models::{
    AuditLog, Company, CompanyProduct, MoveKind, Partner, PoState, Product, ProductType, PurchaseOrder, Receipt,
    ReceiptLine, StockLevel, StockMove, Unit, UnitCategory,
};
use app::purchasing;
use app::receiving::{self, ReceiveInput};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::json;

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// Every field error of a refused call, in order.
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

/// Two companies, Acme Supply and a Hex bolt M8 counted in pcs; entries are written as Alpha's
/// member.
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
    let mut company = company.clone();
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

async fn moves_of(receipt: &Receipt) -> Vec<StockMove> {
    StockMove::query()
        .filter(StockMove::source_type.eq(Receipt::SOURCE_TYPE) & StockMove::source_id.eq(receipt.id))
        .order_by(StockMove::id)
        .get()
        .await
        .expect("moves")
}

async fn receipt_lines(receipt: &Receipt) -> Vec<ReceiptLine> {
    ReceiptLine::query()
        .filter(ReceiptLine::receipt_id.eq(receipt.id))
        .order_by(ReceiptLine::id)
        .get()
        .await
        .expect("receipt lines")
}

fn input(location_id: i64, lines: Vec<(i64, Decimal)>) -> ReceiveInput {
    ReceiveInput {
        location_id,
        supplier_reference: None,
        notes: None,
        lines,
    }
}

async fn named_entries(order: &PurchaseOrder, event: &str) -> Vec<AuditLog> {
    entries(PurchaseOrder::RECORD_TYPE, order.id)
        .await
        .expect("entries")
        .into_iter()
        .filter(|entry| entry.event == event)
        .collect()
}

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old: old.map(str::to_owned),
        new: new.map(str::to_owned),
    }
}

// ---------------------------------------------------------------------------------------------
// Receiving, units and cost
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn receiving_6_of_10_then_4_stocks_10_and_receives_the_po(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "12")]).await?;
    let line = po_lines(&order).await?.remove(0);
    let stock = main_location(&s.alpha).await?;

    let first = receive_po(&s.alpha, &order, &["6"]).await?;
    assert_eq!(reload(&order).await.state, PoState::PartiallyReceived);
    assert_eq!(po_lines(&order).await?[0].received_quantity, d("6"));
    assert_eq!(on_hand(&s.alpha, &bolt).await, "6");
    assert_eq!(first.company_id, s.alpha.id);
    assert_eq!(first.purchase_order_id, order.id);
    assert_eq!(first.location_id, stock.id);
    assert_eq!(first.received_by, Some(s.alpha_user.id));

    // The receipt line copies the PO line's product, unit and factor; its move points back.
    let lines = receipt_lines(&first).await;
    assert_eq!(lines.len(), 1);
    let moves = moves_of(&first).await;
    assert_eq!(moves.len(), 1);
    let (received, moved) = (&lines[0], &moves[0]);
    assert_eq!(
        (received.purchase_order_line_id, received.product_id, received.unit_id),
        (line.id, line.product_id, line.unit_id)
    );
    assert_eq!(received.unit_factor, line.unit_factor);
    assert_eq!(received.quantity, d("6"));
    assert_eq!(received.stock_quantity, Some(d("6")));
    assert_eq!(
        received.unit_cost.as_ref().map(Decimal::to_string).as_deref(),
        Some("12.0000")
    );
    assert_eq!(received.stock_move_id, Some(moved.id));
    assert_eq!(moved.kind, MoveKind::Receipt);
    assert_eq!(
        (moved.source_type.as_deref(), moved.source_id),
        (Some(Receipt::SOURCE_TYPE), Some(first.id))
    );
    assert_eq!((moved.to_location_id, moved.from_location_id), (Some(stock.id), None));
    assert_eq!(moved.user_id, Some(s.alpha_user.id));

    let second = receive_po(&s.alpha, &order, &["4"]).await?;
    assert_ne!(second.number, first.number);
    assert_eq!(reload(&order).await.state, PoState::Received);
    assert_eq!(po_lines(&order).await?[0].received_quantity, d("10"));
    assert_eq!(on_hand(&s.alpha, &bolt).await, "10");
    Ok(())
}

#[laravel::test]
async fn five_boxes_of_100_go_in_as_500_pcs_at_the_price_per_pcs(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "5", "250.00").in_unit(box_of_100.id)],
    )
    .await?;

    let receipt = receive_po(&s.alpha, &order, &["5"]).await?;

    assert_eq!(on_hand(&s.alpha, &bolt).await, "500");
    let line = receipt_lines(&receipt).await.remove(0);
    assert_eq!((line.quantity.clone(), line.unit_id), (d("5"), box_of_100.id));
    assert_eq!(line.stock_quantity.map(|q| q.to_string()).as_deref(), Some("500.000"));
    assert_eq!(line.unit_cost.map(|c| c.to_string()).as_deref(), Some("2.5000"));
    let moved = moves_of(&receipt).await.remove(0);
    assert_eq!(moved.quantity, d("500"));
    assert_eq!(moved.unit_cost.to_string(), "2.5000");
    let settings = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("settings");
    assert_eq!(settings.average_cost.with_scale(4).to_string(), "2.5000");
    assert_eq!(reload(&order).await.state, PoState::Received);
    Ok(())
}

#[laravel::test]
async fn receiving_10_at_12_onto_10_at_10_averages_11(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let first = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "10.00")]).await?;
    let second = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "12.00")]).await?;

    receive_po(&s.alpha, &first, &["10"]).await?;
    receive_po(&s.alpha, &second, &["10"]).await?;

    let settings = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("settings");
    assert_eq!(settings.average_cost.with_scale(4).to_string(), "11.0000");
    assert_eq!(on_hand(&s.alpha, &bolt).await, "20");
    // Logged on the product settings, as every receipt's cost change is.
    let logged = entries("product_settings", settings.id).await?;
    assert!(
        logged.iter().any(|entry| entry
            .changes
            .0
            .iter()
            .any(|c| c.field == "Average cost" && c.new.as_deref().is_some_and(|new| new.starts_with("11.00")))),
        "{:?}",
        logged.iter().map(|entry| &entry.changes.0).collect::<Vec<_>>()
    );
    Ok(())
}

#[laravel::test]
async fn a_service_line_is_received_without_a_stock_move(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let installation = service(&s.alpha).await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "2", "5"), po_line(&installation, "1", "500")],
    )
    .await?;

    // The Service alone: a receipt with no moves at all.
    let receipt = receive_po(&s.alpha, &order, &["", "1"]).await?;
    let lines = receipt_lines(&receipt).await;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].product_id, installation.id);
    assert_eq!(
        (&lines[0].stock_quantity, &lines[0].unit_cost, lines[0].stock_move_id),
        (&None, &None, None)
    );
    assert!(moves_of(&receipt).await.is_empty());
    assert!(
        CompanyProduct::for_company(s.alpha.id, installation.id)
            .await?
            .is_none()
    );
    assert_eq!(reload(&order).await.state, PoState::PartiallyReceived);

    let receipt = receive_po(&s.alpha, &order, &["2", ""]).await?;
    assert_eq!(moves_of(&receipt).await.len(), 1);
    assert_eq!(reload(&order).await.state, PoState::Received);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The over-receipt tolerance
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_tolerance_lets_a_line_go_over_by_its_percent(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    set_tolerance(&s.alpha, "2").await?;
    let flour = flour(&s.alpha).await?;

    let once = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&flour, "100", "3")]).await?;
    assert_eq!(
        refusal(receive_po(&s.alpha, &once, &["103"]).await),
        (
            "lines.0.quantity".to_owned(),
            "At most 102 kg can be received (100 kg ordered + 2%).".to_owned()
        )
    );
    assert_eq!(reload(&once).await.state, PoState::Approved);
    receive_po(&s.alpha, &once, &["101.5"]).await?;
    assert_eq!(reload(&once).await.state, PoState::Received);
    assert_eq!(on_hand(&s.alpha, &flour).await, "101.5");

    // 100, then 2 more: exactly the cap. A second line keeps the PO open between them (a received
    // PO takes nothing more).
    let two_lines = || vec![po_line(&flour, "100", "3"), po_line(&bolt, "1", "1")];
    let twice = approved_po(&s.alpha, &acme, &s.alpha_user, two_lines()).await?;
    receive_po(&s.alpha, &twice, &["100", ""]).await?;
    assert_eq!(reload(&twice).await.state, PoState::PartiallyReceived);
    receive_po(&s.alpha, &twice, &["2", ""]).await?;
    assert_eq!(po_lines(&twice).await?[0].received_quantity, d("102"));

    // 100, then 2.001: over by a gram.
    let over = approved_po(&s.alpha, &acme, &s.alpha_user, two_lines()).await?;
    receive_po(&s.alpha, &over, &["100", ""]).await?;
    assert_eq!(
        refusal(receive_po(&s.alpha, &over, &["2.001", ""]).await),
        (
            "lines.0.quantity".to_owned(),
            "At most 102 kg can be received (100 kg ordered + 2%); 100 kg already received.".to_owned()
        )
    );
    assert_eq!(po_lines(&over).await?[0].received_quantity, d("100"));

    // Once received, a PO takes nothing more, even within the tolerance.
    assert_eq!(refusal(receive_po(&s.alpha, &once, &["0.5"]).await).0, "state");
    Ok(())
}

#[laravel::test]
async fn the_tolerance_applies_to_a_pcs_line_and_beta_keeps_its_own(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    set_tolerance(&s.alpha, "10").await?;

    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    assert_eq!(
        refusal(receive_po(&s.alpha, &order, &["11.001"]).await).1,
        "At most 11 pcs can be received (10 pcs ordered + 10%)."
    );
    receive_po(&s.alpha, &order, &["11"]).await?;

    // Beta's tolerance is still 0.
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "10", "1")]).await?;
    assert_eq!(
        refusal(receive_po(&s.beta, &beta_order, &["10.001"]).await).1,
        "At most 10 pcs can be received (10 pcs ordered)."
    );
    receive_po(&s.beta, &beta_order, &["10"]).await?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// What is refused
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn only_approved_and_partially_received_pos_can_be_received(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    for (state, says) in [
        (PoState::Draft, "is draft, so it can't be received."),
        (PoState::ToApprove, "is waiting for approval."),
        (PoState::Received, "is already received."),
        (PoState::Cancelled, "is cancelled, so it can't be received."),
    ] {
        let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
        let order = set_po_state(&order, state).await?;
        assert_eq!(
            refusal(receive_po(&s.alpha, &order, &["1"]).await),
            ("state".to_owned(), format!("{} {says}", order.number)),
            "{state:?}"
        );
        assert_eq!(reload(&order).await.state, state);
    }
    assert_eq!(on_hand(&s.alpha, &bolt).await, "0");
    assert_eq!(Receipt::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn lines_of_other_pos_duplicates_and_bad_quantities_are_refused(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let flour = flour(&s.alpha).await?;
    let gram = create!(Unit::factory() {
        name: "Gram",
        unit_category_id: UnitCategory::WEIGHT,
        factor: d("0.001"),
    })
    .await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&bolt, "10", "1"),
            po_line(&flour, "500", "0.01").in_unit(gram.id),
        ],
    )
    .await?;
    let lines = po_lines(&order).await?;
    let other = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    let other_line = po_lines(&other).await?.remove(0);
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "10", "1")]).await?;
    let beta_line = po_lines(&beta_order).await?.remove(0);
    let stock = main_location(&s.alpha).await?.id;

    let errors = refusals(
        receiving::receive(
            &s.alpha,
            order.id,
            input(
                stock,
                vec![
                    (other_line.id, d("1")),
                    (beta_line.id, d("1")),
                    (lines[0].id, d("1")),
                    (lines[0].id, d("1")),
                    (lines[1].id, d("0.4")),
                ],
            ),
        )
        .await,
    );
    let message = |text: &str| text.to_owned();
    assert_eq!(
        errors,
        vec![
            (
                "lines.0.quantity".to_owned(),
                message(&format!("This line isn't on {}.", order.number))
            ),
            (
                "lines.1.quantity".to_owned(),
                message(&format!("This line isn't on {}.", order.number))
            ),
            ("lines.3.quantity".to_owned(), message("This line is listed twice.")),
            (
                "lines.4.quantity".to_owned(),
                message("That is less than 0.001 kg, too little to put in stock.")
            ),
        ]
    );

    let refused = async |quantity: &str| {
        let lines = vec![(lines[0].id, d(quantity))];
        refusal(receiving::receive(&s.alpha, order.id, input(stock, lines)).await)
    };
    assert_eq!(refused("-1").await.1, "The quantity can't be negative.");
    assert_eq!(refused("1.0001").await.1, "The quantity may have at most 3 decimals.");
    assert_eq!(refused("100000000000").await.1, "The quantity is too large.");
    assert_eq!(
        refused("0").await,
        ("lines".to_owned(), "Enter a quantity on at least one line.".to_owned())
    );
    assert_eq!(
        refusal(receiving::receive(&s.alpha, order.id, input(stock, vec![])).await),
        ("lines".to_owned(), "Enter a quantity on at least one line.".to_owned())
    );
    let too_many = vec![(lines[0].id, d("0")); 201];
    assert_eq!(
        refusal(receiving::receive(&s.alpha, order.id, input(stock, too_many)).await).0,
        "lines"
    );

    assert_eq!(Receipt::query().count().await?, 0);
    assert_eq!(StockMove::query().count().await?, 0);
    assert!(
        po_lines(&order)
            .await?
            .iter()
            .all(|line| line.received_quantity.is_zero())
    );
    Ok(())
}

#[laravel::test]
async fn an_archived_or_another_companys_location_is_refused(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    let line = po_lines(&order).await?.remove(0);
    let mut shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    audit::transaction(async || {
        update!(shelf { active: false }).await?;
        Ok(())
    })
    .await?;
    let beta_stock = main_location(&s.beta).await?;

    let receive_at =
        |location_id: i64| receiving::receive(&s.alpha, order.id, input(location_id, vec![(line.id, d("1"))]));
    assert_eq!(
        refusal(receive_at(shelf.id).await),
        ("location_id".to_owned(), "WH/Shelf A is archived.".to_owned())
    );
    assert_eq!(
        refusal(receive_at(beta_stock.id).await),
        ("location_id".to_owned(), "Pick a location of this company.".to_owned())
    );
    assert_eq!(Receipt::query().count().await?, 0);
    assert_eq!(on_hand(&s.alpha, &bolt).await, "0");
    assert_eq!(StockLevel::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn another_companys_po_is_not_found(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "10", "1")]).await?;
    let beta_line = po_lines(&beta_order).await?.remove(0);
    let stock = main_location(&s.alpha).await?.id;

    let received = receiving::receive(&s.alpha, beta_order.id, input(stock, vec![(beta_line.id, d("1"))])).await;
    assert_eq!(received.expect_err("not Alpha's").status().as_u16(), 404);
    // No backorder through Alpha: not found either, nothing written.
    set_po_state(&beta_order, PoState::PartiallyReceived).await?;
    let closed = receiving::close_backorder(&s.alpha, beta_order.id).await;
    assert_eq!(closed.expect_err("not Alpha's").status().as_u16(), 404);
    assert_eq!(reload(&beta_order).await.state, PoState::PartiallyReceived);
    assert_eq!(Receipt::query().count().await?, 0);
    assert_eq!(on_hand(&s.beta, &bolt).await, "0");
    Ok(())
}

#[laravel::test]
async fn back_to_draft_and_cancel_are_refused_after_a_receipt(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["purchase_manager"]).await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    receive_po(&s.alpha, &order, &["6"]).await?;

    for step in ["draft", "cancellation"] {
        app.post(format!("/alpha/purchase-orders/{}/{step}", order.id))
            .json(json!({}))
            .acting_as(&s.alpha_user)
            .await
            .assert_invalid(&["state"]);
    }
    assert_eq!(reload(&order).await.state, PoState::PartiallyReceived);
    Ok(())
}

#[laravel::test]
async fn a_services_running_total_stops_below_the_quantity_limit(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    set_tolerance(&s.alpha, "100").await?;
    let installation = service(&s.alpha).await?;
    // The bolt line keeps the PO open after the first receipt.
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&installation, "90000000000", "0.001"), po_line(&bolt, "1", "1")],
    )
    .await?;

    receive_po(&s.alpha, &order, &["90000000000", ""]).await?;
    // 180,000,000,000 is within the 100% tolerance, but no longer fits `received_quantity`.
    assert_eq!(
        refusal(receive_po(&s.alpha, &order, &["90000000000", ""]).await),
        ("lines.0.quantity".to_owned(), "The quantity is too large.".to_owned())
    );
    assert_eq!(po_lines(&order).await?[0].received_quantity, d("90000000000"));
    assert_eq!(Receipt::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn a_stock_level_reaching_the_quantity_limit_is_refused_on_lines(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let line = || vec![po_line(&bolt, "60000000000", "0.001")];
    let first = approved_po(&s.alpha, &acme, &s.alpha_user, line()).await?;
    let second = approved_po(&s.alpha, &acme, &s.alpha_user, line()).await?;
    receive_po(&s.alpha, &first, &["60000000000"]).await?;

    // Each receipt fits on its own; the level they make together doesn't (the stock engine says
    // so, under `lines`, as no single line field names it).
    assert_eq!(
        refusals(receive_po(&s.alpha, &second, &["60000000000"]).await),
        vec![(
            "lines".to_owned(),
            "That would be more pcs than can be stored at WH/Stock.".to_owned()
        )]
    );
    assert_eq!(reload(&second).await.state, PoState::Approved);
    assert!(po_lines(&second).await?[0].received_quantity.is_zero());
    assert_eq!(on_hand(&s.alpha, &bolt).await, "60000000000");
    assert_eq!(Receipt::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn a_cost_per_stock_unit_too_large_to_store_is_refused(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, .. } = setup().await?;
    let flour = flour(&s.alpha).await?;
    let gram = create!(Unit::factory() {
        name: "Gram",
        unit_category_id: UnitCategory::WEIGHT,
        factor: d("0.001"),
    })
    .await?;
    // 10,000,000 per g is 10,000,000,000 per kg: past NUMERIC(14,4).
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

#[laravel::test]
async fn a_cost_per_stock_unit_rounds_half_up_to_4_decimals(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let box_of_3 = create!(Unit::factory() { name: "Box of 3", factor: Decimal::from(3) }).await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&bolt, "1", "1.00").in_unit(box_of_3.id),
            po_line(&washer, "1", "2.00").in_unit(box_of_3.id),
        ],
    )
    .await?;

    let receipt = receive_po(&s.alpha, &order, &["1", "1"]).await?;

    // 1.00 / 3 = 0.33333.. and 2.00 / 3 = 0.66666..: down, then up.
    let on_lines: Vec<String> = receipt_lines(&receipt)
        .await
        .iter()
        .map(|line| line.unit_cost.as_ref().expect("a cost").to_string())
        .collect();
    assert_eq!(on_lines, ["0.3333", "0.6667"]);
    let on_moves: Vec<String> = moves_of(&receipt)
        .await
        .iter()
        .map(|moved| moved.unit_cost.with_scale(4).to_string())
        .collect();
    assert_eq!(on_moves, ["0.3333", "0.6667"]);
    assert_eq!(on_hand(&s.alpha, &bolt).await, "3");
    assert_eq!(on_hand(&s.alpha, &washer).await, "3");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// No backorder
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn no_backorder_after_6_of_10_receives_the_po_and_drops_the_forecast(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;

    // Approved with nothing received: cancel it instead.
    let (field, message) = refusal(receiving::close_backorder(&s.alpha, order.id).await);
    assert_eq!(field, "state");
    assert_eq!(
        message,
        format!("{} has received nothing yet. Cancel it instead.", order.number)
    );

    receive_po(&s.alpha, &order, &["6"]).await?;
    assert_eq!(purchasing::still_to_receive(s.alpha.id, &bolt).await?, d("4"));

    receiving::close_backorder(&s.alpha, order.id).await?;
    let closed = reload(&order).await;
    assert_eq!(closed.state, PoState::Received);
    assert_eq!(closed.closed_by, Some(s.alpha_user.id));
    assert!(closed.closed_at.is_some());
    assert!(purchasing::still_to_receive(s.alpha.id, &bolt).await?.is_zero());
    assert_eq!(on_hand(&s.alpha, &bolt).await, "6");

    let logged = named_entries(&order, "po.closed").await;
    assert_eq!(logged.len(), 1);
    assert_eq!(
        logged[0].changes.0,
        vec![
            change("State", Some("Partially received"), Some("Received")),
            change("Not received", None, Some("Hex bolt M8: 4 pcs")),
        ]
    );
    assert_eq!(logged[0].user_id, Some(s.alpha_user.id));

    // Once received, nothing more comes in and it can't close again.
    assert_eq!(refusal(receive_po(&s.alpha, &order, &["1"]).await).0, "state");
    assert_eq!(refusal(receiving::close_backorder(&s.alpha, order.id).await).0, "state");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Numbers and history
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn each_companys_first_receipt_is_rcpt2600001(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-01T00:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    let Setup { s, acme, bolt } = setup().await?;
    let alpha_order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    let beta_order = approved_po(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "10", "1")]).await?;

    assert_eq!(receive_po(&s.alpha, &alpha_order, &["1"]).await?.number, "RCPT2600001");
    assert_eq!(receive_po(&s.beta, &beta_order, &["1"]).await?.number, "RCPT2600001");
    assert_eq!(receive_po(&s.alpha, &alpha_order, &["1"]).await?.number, "RCPT2600002");
    Ok(())
}

#[laravel::test]
async fn each_receipt_writes_one_po_received_entry(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&bolt, "10", "250").in_unit(box_of_100.id),
            po_line(&washer, "10", "1"),
        ],
    )
    .await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    let lines = po_lines(&order).await?;

    let first = receiving::receive(
        &s.alpha,
        order.id,
        ReceiveInput {
            location_id: shelf.id,
            supplier_reference: Some("  DR-7781 ".to_owned()),
            notes: Some("Two boxes dented.".to_owned()),
            lines: vec![(lines[0].id, d("6")), (lines[1].id, d("10"))],
        },
    )
    .await?;
    assert_eq!(first.supplier_reference.as_deref(), Some("DR-7781"));
    assert_eq!(first.notes.as_deref(), Some("Two boxes dented."));

    let logged = named_entries(&order, "po.received").await;
    assert_eq!(logged.len(), 1);
    assert_eq!(
        logged[0].changes.0,
        vec![
            change("State", Some("Approved"), Some("Partially received")),
            change("Receipt", None, Some(&first.number)),
            change("Location", None, Some("WH/Shelf A")),
            change("Reference", None, Some("DR-7781")),
            change(
                "Lines received",
                None,
                Some("Hex bolt M8: 6 Box of 100; Washer M8: 10 pcs")
            ),
        ]
    );
    assert_eq!(logged[0].user_id, Some(s.alpha_user.id));
    assert_eq!(logged[0].company_id, Some(s.alpha.id));

    // The second: the state reaches received, no reference; still one entry per receipt and
    // nothing else on the PO or its lines.
    let before = entries(PurchaseOrder::RECORD_TYPE, order.id).await?.len();
    let second = receive_po(&s.alpha, &order, &["4", ""]).await?;
    let logged = named_entries(&order, "po.received").await;
    assert_eq!(logged.len(), 2);
    assert_eq!(
        logged[1].changes.0,
        vec![
            change("State", Some("Partially received"), Some("Received")),
            change("Receipt", None, Some(&second.number)),
            change("Location", None, Some("WH/Stock")),
            change("Lines received", None, Some("Hex bolt M8: 4 Box of 100")),
        ]
    );
    assert_eq!(entries(PurchaseOrder::RECORD_TYPE, order.id).await?.len(), before + 1);
    for line in &lines {
        assert!(
            entries(app::models::PurchaseOrderLine::RECORD_TYPE, line.id)
                .await?
                .iter()
                .all(|e| e.event != "updated")
        );
    }

    // A third receipt that leaves the state as it was has no State change.
    let more = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&washer, "10", "1")]).await?;
    receive_po(&s.alpha, &more, &["2"]).await?;
    receive_po(&s.alpha, &more, &["2"]).await?;
    let logged = named_entries(&more, "po.received").await;
    assert_eq!(logged.len(), 2);
    assert!(logged[1].changes.0.iter().all(|c| c.field != "State"));
    Ok(())
}

#[laravel::test]
async fn lines_sent_out_of_order_are_received_in_the_po_line_order(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let washer = product(&s.alpha, "Washer M8", "WASH-M8").await?;
    let order = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "10", "1"), po_line(&washer, "10", "1")],
    )
    .await?;
    let lines = po_lines(&order).await?;
    let stock = main_location(&s.alpha).await?.id;
    let input = |first: &str, second: &str| ReceiveInput {
        location_id: stock,
        supplier_reference: None,
        notes: None,
        lines: vec![(lines[1].id, d(first)), (lines[0].id, d(second))],
    };

    // Errors stay on the index the line was sent at.
    assert_eq!(
        refusal(receiving::receive(&s.alpha, order.id, input("-1", "1")).await),
        (
            "lines.0.quantity".to_owned(),
            "The quantity can't be negative.".to_owned()
        )
    );

    let receipt = receiving::receive(&s.alpha, order.id, input("2", "3")).await?;
    let received: Vec<i64> = ReceiptLine::query()
        .filter(ReceiptLine::receipt_id.eq(receipt.id))
        .order_by(ReceiptLine::id)
        .get()
        .await?
        .iter()
        .map(|line| line.purchase_order_line_id)
        .collect();
    assert_eq!(received, vec![lines[0].id, lines[1].id]);
    let logged = named_entries(&order, "po.received").await;
    assert!(logged[0].changes.0.contains(&change(
        "Lines received",
        None,
        Some("Hex bolt M8: 3 pcs; Washer M8: 2 pcs")
    )));
    Ok(())
}

#[laravel::test]
async fn a_reference_too_long_or_with_a_nul_is_refused(_app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt } = setup().await?;
    let order = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "1")]).await?;
    let line = po_lines(&order).await?.remove(0);
    let stock = main_location(&s.alpha).await?.id;
    let with = |reference: String, notes: Option<String>| ReceiveInput {
        location_id: stock,
        supplier_reference: Some(reference),
        notes,
        lines: vec![(line.id, d("1"))],
    };

    let long = "x".repeat(Receipt::MAX_REFERENCE + 1);
    assert_eq!(
        refusal(receiving::receive(&s.alpha, order.id, with(long, None)).await).0,
        "supplier_reference"
    );
    assert_eq!(
        refusal(receiving::receive(&s.alpha, order.id, with("DR\0 1".to_owned(), None)).await).0,
        "supplier_reference"
    );
    assert_eq!(
        refusal(receiving::receive(&s.alpha, order.id, with("DR-1".to_owned(), Some("a\0b".to_owned()))).await).0,
        "notes"
    );
    let fits = "x".repeat(Receipt::MAX_REFERENCE);
    receiving::receive(&s.alpha, order.id, with(fits, None)).await?;
    Ok(())
}
