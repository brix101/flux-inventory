//! The stock engine (`stock::apply`): moves, levels, average cost, units, history and the
//! database's own guards below it.

use crate::support::{entries, location, main_location, main_warehouse, manager_of, product, receive, two_companies};
use app::audit::{self, FieldChange};
use app::models::{
    AdjustmentReason, AuditLog, CompanyProduct, Location, MoveKind, Product, StockLevel, StockMove, Unit, UnitCategory,
    User, Warehouse,
};
use app::stock::{self, NewMove};
use laravel::db;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::validation::{InvalidInput, invalid};
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// The field and message a refused call failed with.
fn refusal<T: std::fmt::Debug>(result: laravel::Result<T>) -> (String, String) {
    let error = result.expect_err("refused");
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("not a validation error: {error}"));
    let (field, messages) = invalid.errors().first().expect("an error");
    (field.clone(), messages[0].clone())
}

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old: old.map(str::to_owned),
        new: new.map(str::to_owned),
    }
}

async fn average_cost(company_id: i64, product: &Product) -> laravel::Result<Decimal> {
    Ok(CompanyProduct::for_company(company_id, product.id)
        .await?
        .expect("a settings row")
        .average_cost)
}

/// The quantity at a location, or None when it has no level row.
async fn level(location: &Location, product: &Product) -> laravel::Result<Option<Decimal>> {
    Ok(StockLevel::query()
        .filter(StockLevel::location_id.eq(location.id) & StockLevel::product_id.eq(product.id))
        .first()
        .await?
        .map(|level| level.quantity))
}

async fn moves_of(product: &Product) -> laravel::Result<Vec<StockMove>> {
    StockMove::query()
        .filter(StockMove::product_id.eq(product.id))
        .order_by(StockMove::id)
        .get()
        .await
}

async fn apply_one(company: &app::models::Company, new: NewMove) -> laravel::Result<StockMove> {
    Ok(stock::apply(company, vec![new]).await?.remove(0))
}

// --- Average cost ------------------------------------------------------------------------------

#[laravel::test]
async fn receipts_set_a_moving_average_cost(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock_location = main_location(&s.alpha).await?;

    let first = receive(&s.alpha, &bolt, &stock_location, "10", "10.00").await?;
    let second = receive(&s.alpha, &bolt, &stock_location, "10", "12.00").await?;

    assert_eq!(first.kind, MoveKind::Receipt);
    assert_eq!(first.average_cost_after.to_string(), "10.0000");
    assert_eq!(second.unit_cost.to_string(), "12.0000");
    assert_eq!(second.average_cost_after.to_string(), "11.0000");
    assert_eq!(second.quantity_after.to_string(), "20.000");
    assert_eq!(second.from_location_id, None);
    assert_eq!(second.to_location_id, Some(stock_location.id));

    assert_eq!(average_cost(s.alpha.id, &bolt).await?, d("11"));
    assert_eq!(level(&stock_location, &bolt).await?, Some(d("20")));
    assert_eq!(stock::totals(s.alpha.id, bolt.id).await?, (d("20"), d("0")));
    // Beta's stock of the same shared product is its own.
    assert_eq!(stock::totals(s.beta.id, bolt.id).await?, (d("0"), d("0")));

    Ok(())
}

#[laravel::test]
async fn adjustments_and_transfers_move_at_the_average_and_keep_it(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock_location = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    receive(&s.alpha, &bolt, &stock_location, "10", "10.00").await?;
    receive(&s.alpha, &bolt, &stock_location, "10", "12.00").await?;

    let damaged = apply_one(
        &s.alpha,
        NewMove::adjust_out(bolt.id, stock_location.id, d("4"), AdjustmentReason::Damaged),
    )
    .await?;
    let moved = apply_one(
        &s.alpha,
        NewMove::transfer(bolt.id, stock_location.id, shelf.id, d("4")),
    )
    .await?;
    let found = apply_one(
        &s.alpha,
        NewMove::adjust_in(bolt.id, shelf.id, d("2"), AdjustmentReason::Found),
    )
    .await?;

    for (row, after) in [(&damaged, "16.000"), (&moved, "16.000"), (&found, "18.000")] {
        assert_eq!(row.unit_cost.to_string(), "11.0000", "{:?}", row.kind);
        assert_eq!(row.average_cost_after.to_string(), "11.0000");
        assert_eq!(row.quantity_after.to_string(), after);
    }
    assert_eq!(damaged.reason, Some(AdjustmentReason::Damaged));
    assert_eq!(damaged.to_location_id, None);
    assert_eq!(average_cost(s.alpha.id, &bolt).await?, d("11"));
    assert_eq!(level(&stock_location, &bolt).await?, Some(d("12")));
    assert_eq!(level(&shelf, &bolt).await?, Some(d("6")));

    Ok(())
}

#[laravel::test]
async fn the_cost_stays_at_zero_on_hand_and_the_next_receipt_replaces_it(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock_location = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock_location, "5", "10.00").await?;

    let out = apply_one(
        &s.alpha,
        NewMove::adjust_out(bolt.id, stock_location.id, d("5"), AdjustmentReason::Scrap),
    )
    .await?;
    assert_eq!(out.quantity_after, d("0"));
    assert_eq!(average_cost(s.alpha.id, &bolt).await?, d("10"));

    let next = receive(&s.alpha, &bolt, &stock_location, "2", "7.50").await?;
    assert_eq!(next.average_cost_after.to_string(), "7.5000");
    assert_eq!(average_cost(s.alpha.id, &bolt).await?, d("7.5"));

    Ok(())
}

#[laravel::test]
async fn a_receipt_without_a_cost_goes_in_at_the_average(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock_location = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &stock_location, "3", "4.00").await?;

    let at_average = apply_one(&s.alpha, NewMove::receipt(bolt.id, stock_location.id, d("1"), None)).await?;

    assert_eq!(at_average.unit_cost.to_string(), "4.0000");
    assert_eq!(at_average.average_cost_after.to_string(), "4.0000");
    assert_eq!(at_average.quantity_after, d("4"));

    Ok(())
}

// --- Units -------------------------------------------------------------------------------------

#[laravel::test]
async fn a_receipt_in_boxes_is_counted_in_the_stock_unit(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock_location = main_location(&s.alpha).await?;
    let pcs = Unit::find_or_fail(Unit::PCS).await?;
    let box_of_100 = create!(Unit::factory() { name: "Box of 100", factor: Decimal::from(100) }).await?;

    let quantity = Unit::to_stock(&d("5"), &box_of_100, &pcs)?;
    let unit_cost = Unit::price_to_stock(&d("250.00"), &box_of_100, &pcs)?;
    assert_eq!(quantity.to_string(), "500.000");
    assert_eq!(unit_cost.to_string(), "2.5000");

    let received = apply_one(
        &s.alpha,
        NewMove::receipt(bolt.id, stock_location.id, quantity, Some(unit_cost)),
    )
    .await?;
    assert_eq!(received.quantity, d("500"));
    assert_eq!(received.unit_cost.to_string(), "2.5000");
    assert_eq!(level(&stock_location, &bolt).await?, Some(d("500")));

    // Back the other way: 7 pcs is 0.07 of a box, and 1.00 a pcs is 100.00 a box.
    assert_eq!(Unit::to_stock(&d("7"), &pcs, &box_of_100)?.to_string(), "0.070");
    assert_eq!(
        Unit::price_to_stock(&d("1"), &pcs, &box_of_100)?.to_string(),
        "100.0000"
    );

    Ok(())
}

#[laravel::test]
async fn a_conversion_rounds_half_up_and_refuses_zero_or_another_category(_app: Application) -> laravel::Result<()> {
    let kg = Unit::find_or_fail(Unit::KG).await?;
    let pcs = Unit::find_or_fail(Unit::PCS).await?;
    let gram = create!(Unit {
        unit_category_id: UnitCategory::WEIGHT,
        name: "g",
        factor: d("0.001")
    })
    .await?;
    let box_of_3 = create!(Unit::factory() { name: "Box of 3", factor: Decimal::from(3) }).await?;

    // 1.5 g and 2.5 g are 0.0015 and 0.0025 kg: half up gives 0.002 and 0.003 (half-even 0.002 twice).
    assert_eq!(Unit::to_stock(&d("1.5"), &gram, &kg)?.to_string(), "0.002");
    assert_eq!(Unit::to_stock(&d("2.5"), &gram, &kg)?.to_string(), "0.003");
    // 10.00 a box of 3 is 3.3333.. a pcs; 0.00005 rounds half up to 0.0001.
    assert_eq!(
        Unit::price_to_stock(&d("10.00"), &box_of_3, &pcs)?.to_string(),
        "3.3333"
    );
    assert_eq!(Unit::price_to_stock(&d("0.00005"), &pcs, &pcs)?.to_string(), "0.0001");

    assert_eq!(refusal(Unit::to_stock(&d("0.4"), &gram, &kg)).0, "quantity");
    assert_eq!(refusal(Unit::to_stock(&d("1"), &kg, &pcs)).0, "unit_id");
    assert_eq!(refusal(Unit::price_to_stock(&d("1"), &kg, &pcs)).0, "unit_id");

    Ok(())
}

#[laravel::test]
async fn a_unit_that_is_a_moved_products_stock_unit_is_in_use(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = manager_of(&s.alpha, "Ivy Manager", "ivy@stock.test").await?;
    let pack = create!(Unit::factory() { name: "Pack of 6", factor: Decimal::from(6) }).await?;
    let bolt = create!(Product::factory() {
        name: "Hex bolt M8",
        sku: "HB-M8",
        owner_company: &s.alpha,
        stock_unit_id: pack.id,
        purchase_unit_id: pack.id,
    })
    .await?;
    let moved = receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "2", "60").await?;
    assert_eq!(moved.quantity, d("2"), "the move is in the product's stock unit");

    app.delete(format!("/alpha/units/{}", pack.id))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_invalid(&["unit"]);
    assert!(Unit::query().filter(Unit::id.eq(pack.id)).exists().await?);

    Ok(())
}

// --- Refusals ----------------------------------------------------------------------------------

#[laravel::test]
async fn taking_more_than_is_available_is_refused_and_writes_nothing(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock_location = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    receive(&s.alpha, &bolt, &stock_location, "5", "10.00").await?;
    let mut row = StockLevel::query()
        .filter(StockLevel::location_id.eq(stock_location.id) & StockLevel::product_id.eq(bolt.id))
        .first_or_fail()
        .await?;
    update!(row { reserved: d("2") }).await?;

    let refused = apply_one(
        &s.alpha,
        NewMove::transfer(bolt.id, stock_location.id, shelf.id, d("4")),
    )
    .await;
    assert_eq!(
        refusal(refused),
        ("quantity".to_owned(), "Only 3 pcs available at WH/Stock.".to_owned())
    );

    // Below zero, with nothing reserved in the way.
    update!(row { reserved: d("0") }).await?;
    let below_zero = apply_one(
        &s.alpha,
        NewMove::adjust_out(bolt.id, stock_location.id, d("6"), AdjustmentReason::StockCount),
    )
    .await;
    assert_eq!(refusal(below_zero).1, "Only 5 pcs available at WH/Stock.");

    // A refused move undoes the ones before it in the same call.
    let together = stock::apply(
        &s.alpha,
        vec![
            NewMove::receipt(bolt.id, stock_location.id, d("1"), Some(d("99"))),
            NewMove::transfer(bolt.id, stock_location.id, shelf.id, d("7")),
        ],
    )
    .await;
    assert_eq!(refusal(together).1, "Only 6 pcs available at WH/Stock.");

    assert_eq!(moves_of(&bolt).await?.len(), 1);
    assert_eq!(level(&stock_location, &bolt).await?, Some(d("5")));
    assert_eq!(level(&shelf, &bolt).await?, None);
    assert_eq!(average_cost(s.alpha.id, &bolt).await?, d("10"));
    let move_entries = AuditLog::query()
        .filter(AuditLog::record_type.eq("stock_move"))
        .count()
        .await?;
    assert_eq!(move_entries, 1);
    assert_eq!(
        audit::history(s.alpha.id, "product", bolt.id).await?.len(),
        // The product's creation, its first receipt and that receipt's cost.
        3
    );

    Ok(())
}

#[laravel::test]
async fn malformed_moves_and_services_are_refused(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let delivery =
        create!(Product::factory().service() { name: "Delivery", sku: "SVC-DEL", owner_company: &s.alpha }).await?;
    let stock_location = main_location(&s.alpha).await?;
    let warehouse = main_warehouse(&s.alpha).await?;
    let archived = location(&s.alpha, &warehouse, "Old shelf").await?;
    let mut archiving = archived.clone();
    audit::transaction(async || update!(archiving { active: false }).await).await?;

    let cases = [
        (
            NewMove::receipt(delivery.id, stock_location.id, d("1"), None),
            "product_id",
        ),
        (NewMove::receipt(999_999, stock_location.id, d("1"), None), "product_id"),
        (
            NewMove {
                to: None,
                ..NewMove::receipt(bolt.id, stock_location.id, d("1"), None)
            },
            "from_location_id",
        ),
        (
            NewMove::transfer(bolt.id, stock_location.id, stock_location.id, d("1")),
            "to_location_id",
        ),
        (NewMove::receipt(bolt.id, stock_location.id, d("0"), None), "quantity"),
        (NewMove::receipt(bolt.id, stock_location.id, d("-1"), None), "quantity"),
        (
            NewMove::receipt(bolt.id, stock_location.id, d("1.2345"), None),
            "quantity",
        ),
        (NewMove::receipt(bolt.id, archived.id, d("1"), None), "to_location_id"),
        (
            NewMove::receipt(bolt.id, stock_location.id, d("1"), Some(d("-0.01"))),
            "unit_cost",
        ),
        (
            NewMove::receipt(bolt.id, stock_location.id, d("1"), Some(d("1.23456"))),
            "unit_cost",
        ),
        (
            NewMove {
                reason: None,
                ..NewMove::adjust_in(bolt.id, stock_location.id, d("1"), AdjustmentReason::Found)
            },
            "reason",
        ),
        (
            NewMove::adjust_in(bolt.id, stock_location.id, d("1"), AdjustmentReason::Other),
            "note",
        ),
        (
            NewMove::adjust_in(bolt.id, stock_location.id, d("1"), AdjustmentReason::Other).with_note("  "),
            "note",
        ),
        (
            NewMove {
                reason: Some(AdjustmentReason::Found),
                ..NewMove::receipt(bolt.id, stock_location.id, d("1"), None)
            },
            "reason",
        ),
        (
            NewMove {
                unit_cost: Some(d("1")),
                ..NewMove::adjust_in(bolt.id, stock_location.id, d("1"), AdjustmentReason::Found)
            },
            "unit_cost",
        ),
        (
            NewMove {
                from: Some(archived.id),
                ..NewMove::receipt(bolt.id, stock_location.id, d("1"), None)
            },
            "from_location_id",
        ),
        (
            NewMove {
                to: None,
                ..NewMove::transfer(bolt.id, stock_location.id, archived.id, d("1"))
            },
            "to_location_id",
        ),
    ];
    for (new, field) in cases {
        let described = format!("{new:?}");
        let (refused, message) = refusal(stock::apply(&s.alpha, vec![new]).await);
        assert_eq!(refused, field, "{described}: {message}");
    }

    let (_, message) =
        refusal(apply_one(&s.alpha, NewMove::receipt(delivery.id, stock_location.id, d("1"), None)).await);
    assert_eq!(message, "Delivery is a service, so it has no stock.");
    let (_, message) = refusal(apply_one(&s.alpha, NewMove::receipt(bolt.id, archived.id, d("1"), None)).await);
    assert_eq!(message, "WH/Old shelf is archived.");

    assert!(StockMove::query().get().await?.is_empty());
    assert!(StockLevel::query().get().await?.is_empty());
    assert!(CompanyProduct::for_company(s.alpha.id, delivery.id).await?.is_none());
    assert!(stock::apply(&s.alpha, Vec::new()).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn another_companys_location_is_refused(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let alpha_stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    receive(&s.alpha, &bolt, &alpha_stock, "5", "1").await?;
    receive(&s.beta, &bolt, &beta_stock, "5", "1").await?;

    let into_beta = apply_one(
        &s.alpha,
        NewMove::transfer(bolt.id, alpha_stock.id, beta_stock.id, d("1")),
    )
    .await;
    assert_eq!(
        refusal(into_beta),
        (
            "to_location_id".to_owned(),
            "Pick a location of this company.".to_owned()
        )
    );
    let out_of_beta = apply_one(
        &s.alpha,
        NewMove::transfer(bolt.id, beta_stock.id, alpha_stock.id, d("1")),
    )
    .await;
    assert_eq!(refusal(out_of_beta).0, "from_location_id");
    let receipt = apply_one(&s.alpha, NewMove::receipt(bolt.id, beta_stock.id, d("1"), None)).await;
    assert_eq!(refusal(receipt).0, "to_location_id");

    assert_eq!(level(&beta_stock, &bolt).await?, Some(d("5")));
    assert_eq!(level(&alpha_stock, &bolt).await?, Some(d("5")));
    assert_eq!(moves_of(&bolt).await?.len(), 2);

    Ok(())
}

#[laravel::test]
async fn the_database_refuses_the_same_rows_written_straight_to_it(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let alpha_stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    let warehouse = main_warehouse(&s.alpha).await?;

    let row = async |quantity: &str, from: Option<i64>, to: Option<i64>, source: Option<(&str, i64)>| {
        create!(StockMove {
            company_id: s.alpha.id,
            product_id: bolt.id,
            kind: MoveKind::Receipt,
            from_location_id: from,
            to_location_id: to,
            quantity: d(quantity),
            unit_cost: d("1"),
            average_cost_after: d("1"),
            quantity_after: d("1"),
            source_type: source.map(|(kind, _)| kind.to_owned()),
            source_id: source.and_then(|(_, id)| (id > 0).then_some(id)),
        })
        .await
    };
    let check = |result: laravel::Result<StockMove>, what: &str| {
        assert!(result.is_err_and(|error| db::is_check_violation(&error)), "{what}");
    };

    check(row("0", None, Some(alpha_stock.id), None).await, "a quantity of 0");
    check(row("-1", None, Some(alpha_stock.id), None).await, "a negative quantity");
    check(row("1", None, None, None).await, "a move with no ends");
    check(
        row("1", Some(alpha_stock.id), Some(alpha_stock.id), None).await,
        "the same location on both ends",
    );
    check(
        row("1", None, Some(alpha_stock.id), Some(("receipt", 0))).await,
        "a source type without an id",
    );
    row("1", None, Some(alpha_stock.id), Some(("receipt", 7))).await?;
    let negative_cost = create!(StockMove {
        company_id: s.alpha.id,
        product_id: bolt.id,
        kind: MoveKind::Receipt,
        to_location_id: Some(alpha_stock.id),
        quantity: d("1"),
        unit_cost: d("-1"),
        average_cost_after: d("1"),
        quantity_after: d("1"),
    })
    .await;
    check(negative_cost, "a negative cost");

    let into_beta = row("1", None, Some(beta_stock.id), None).await;
    assert!(
        into_beta.is_err_and(|error| db::is_foreign_key_violation(&error)),
        "Beta's location in Alpha's move"
    );
    let beta_level = create!(StockLevel {
        company_id: s.alpha.id,
        product_id: bolt.id,
        location_id: beta_stock.id
    })
    .await;
    assert!(beta_level.is_err_and(|error| db::is_foreign_key_violation(&error)));
    let beta_warehouse = main_warehouse(&s.beta).await?;
    let cross = create!(Location {
        company_id: s.alpha.id,
        warehouse_id: beta_warehouse.id,
        name: "Cross"
    })
    .await;
    assert!(cross.is_err_and(|error| db::is_foreign_key_violation(&error)));

    let negative = create!(StockLevel {
        company_id: s.alpha.id,
        product_id: bolt.id,
        location_id: alpha_stock.id,
        quantity: d("-1"),
    })
    .await;
    check_level(negative, "negative stock");
    let over_reserved = create!(StockLevel {
        company_id: s.alpha.id,
        product_id: bolt.id,
        location_id: alpha_stock.id,
        quantity: d("1"),
        reserved: d("2"),
    })
    .await;
    check_level(over_reserved, "more reserved than on hand");
    let negative_reserved = create!(StockLevel {
        company_id: s.alpha.id,
        product_id: bolt.id,
        location_id: alpha_stock.id,
        reserved: d("-1"),
    })
    .await;
    check_level(negative_reserved, "negative reserved");
    create!(StockLevel {
        company_id: s.alpha.id,
        product_id: bolt.id,
        location_id: alpha_stock.id
    })
    .await?;
    let twice = create!(StockLevel {
        company_id: s.alpha.id,
        product_id: bolt.id,
        location_id: alpha_stock.id
    })
    .await;
    assert!(
        twice.is_err_and(|error| db::is_unique_violation(&error)),
        "one level per product and location"
    );

    // Locations and warehouses.
    let mut main = alpha_stock.clone();
    let archived = update!(main { active: false }).await;
    assert!(
        archived.is_err_and(|error| db::is_check_violation(&error)),
        "the main location stays active"
    );
    let second_main = create!(Location {
        company_id: s.alpha.id,
        warehouse_id: warehouse.id,
        name: "Other",
        is_main: true
    })
    .await;
    assert!(
        second_main.is_err_and(|error| db::is_unique_violation(&error)),
        "one main location"
    );
    let same_name = create!(Location {
        company_id: s.alpha.id,
        warehouse_id: warehouse.id,
        name: "STOCK"
    })
    .await;
    assert!(
        same_name.is_err_and(|error| db::is_unique_violation(&error)),
        "names ignore case"
    );
    for code in ["wh2", "", "TOOLONGXX", "W-1"] {
        let bad = create!(Warehouse {
            company_id: s.alpha.id,
            name: "North",
            code: code
        })
        .await;
        assert!(bad.is_err(), "code {code:?}");
    }
    let taken = create!(Warehouse {
        company_id: s.alpha.id,
        name: "Again",
        code: "WH"
    })
    .await;
    assert!(taken.is_err_and(|error| db::is_unique_violation(&error)));
    // Beta may use the same code and names: they're per company.
    create!(Warehouse {
        company_id: s.beta.id,
        name: "North",
        code: "NW"
    })
    .await?;
    create!(Warehouse {
        company_id: s.alpha.id,
        name: "North",
        code: "NW"
    })
    .await?;

    Ok(())
}

fn check_level(result: laravel::Result<StockLevel>, what: &str) {
    assert!(result.is_err_and(|error| db::is_check_violation(&error)), "{what}");
}

// --- History -----------------------------------------------------------------------------------

#[laravel::test]
async fn each_move_writes_one_entry_on_the_products_page_in_its_company(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock_location = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;

    let received = receive(&s.alpha, &bolt, &stock_location, "10", "12.50").await?;
    let moved = apply_one(
        &s.alpha,
        NewMove::transfer(bolt.id, stock_location.id, shelf.id, d("2.5")).with_note("For the counter"),
    )
    .await?;
    let lost = apply_one(
        &s.alpha,
        NewMove::adjust_out(bolt.id, shelf.id, d("1"), AdjustmentReason::LostOrStolen),
    )
    .await?;

    let expected = [
        (
            &received,
            "stock.received",
            vec![
                change("Quantity", None, Some("10 pcs")),
                change("To", None, Some("WH/Stock")),
            ],
        ),
        (
            &moved,
            "stock.transferred",
            vec![
                change("Quantity", None, Some("2.5 pcs")),
                change("From", None, Some("WH/Stock")),
                change("To", None, Some("WH/Shelf A")),
                change("Note", None, Some("For the counter")),
            ],
        ),
        (
            &lost,
            "stock.adjusted",
            vec![
                change("Quantity", None, Some("1 pcs")),
                change("From", None, Some("WH/Shelf A")),
                change("Reason", None, Some("Lost or stolen")),
            ],
        ),
    ];
    for (row, event, changes) in expected {
        let logs = entries("stock_move", row.id).await?;
        assert_eq!(logs.len(), 1, "{event}");
        assert_eq!(logs[0].event, event);
        assert_eq!(logs[0].changes.0, changes, "{event}");
        assert_eq!(logs[0].company_id, Some(s.alpha.id));
        assert_eq!(logs[0].subject_type, "product");
        assert_eq!(logs[0].subject_id, bolt.id);
        assert_eq!(logs[0].record_label, "Hex bolt M8");
        assert_eq!(logs[0].user_name, "System");
    }

    let in_alpha = audit::history(s.alpha.id, "product", bolt.id).await?;
    let in_beta = audit::history(s.beta.id, "product", bolt.id).await?;
    let moves_in = |history: &[audit::HistoryEntry]| {
        history
            .iter()
            .filter(|entry| serde_json::to_value(entry).unwrap()["recordType"] == "stock_move")
            .count()
    };
    assert_eq!(moves_in(&in_alpha), 3);
    assert_eq!(moves_in(&in_beta), 0, "a move shows in its own company only");

    Ok(())
}

#[laravel::test]
async fn a_receipt_that_changes_the_cost_writes_one_settings_entry(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    let stock_location = main_location(&s.alpha).await?;
    let settings_entries = async |product: &Product| -> laravel::Result<Vec<AuditLog>> {
        match CompanyProduct::for_company(s.alpha.id, product.id).await? {
            Some(row) => entries("product_settings", row.id).await,
            None => Ok(Vec::new()),
        }
    };

    receive(&s.alpha, &bolt, &stock_location, "10", "10").await?;
    let first = settings_entries(&bolt).await?;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].event, "updated");
    assert_eq!(
        first[0].changes.0,
        [change("Average cost", Some("0.00"), Some("10.00"))]
    );

    // Same cost: the average doesn't move, so no entry.
    receive(&s.alpha, &bolt, &stock_location, "10", "10.0000").await?;
    assert_eq!(settings_entries(&bolt).await?.len(), 1);

    receive(&s.alpha, &bolt, &stock_location, "20", "13").await?;
    let after = settings_entries(&bolt).await?;
    assert_eq!(after.len(), 2);
    assert_eq!(
        after[1].changes.0,
        [change("Average cost", Some("10.00"), Some("11.50"))]
    );

    // A first move that leaves the cost at 0 creates the row and writes no empty entry.
    apply_one(
        &s.alpha,
        NewMove::adjust_in(nut.id, stock_location.id, d("3"), AdjustmentReason::Found),
    )
    .await?;
    assert!(CompanyProduct::for_company(s.alpha.id, nut.id).await?.is_some());
    assert!(settings_entries(&nut).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_move_names_who_made_it(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    audit::act_as(&s.alpha_user);

    let received = receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "1", "1").await?;

    assert_eq!(received.user_id, Some(s.alpha_user.id));
    assert_eq!(entries("stock_move", received.id).await?[0].user_name, "Mia Member");

    Ok(())
}

#[laravel::test]
async fn inside_a_callers_save_the_moves_join_it(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock_location = main_location(&s.alpha).await?;

    let failed: laravel::Result<()> = audit::transaction(async || {
        receive(&s.alpha, &bolt, &stock_location, "4", "2").await?;
        invalid!(document => "The rest of the save failed.");
    })
    .await;
    assert!(failed.is_err());
    assert!(moves_of(&bolt).await?.is_empty());
    assert!(CompanyProduct::for_company(s.alpha.id, bolt.id).await?.is_none());
    assert!(
        audit::history(s.alpha.id, "product", bolt.id)
            .await?
            .iter()
            .all(|entry| serde_json::to_value(entry).unwrap()["recordType"] == "product"),
        "no move or cost entry is left behind"
    );

    audit::transaction(async || receive(&s.alpha, &bolt, &stock_location, "4", "2").await).await?;
    assert_eq!(moves_of(&bolt).await?.len(), 1);

    Ok(())
}

// --- Used by -----------------------------------------------------------------------------------

#[laravel::test]
async fn a_first_move_in_beta_makes_beta_a_user_of_the_product(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let viewer = manager_of(&s.alpha, "Ivy Manager", "ivy@stock.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let used_by = async |user: &User| {
        let mut found = Value::Null;
        app.get(format!("/alpha/products/{}", bolt.id))
            .acting_as(user)
            .await
            .assert_ok()
            .assert_inertia()
            .satisfies("product.usedBy", |value: Value| {
                found = value;
                true
            });
        found
    };
    assert_eq!(used_by(&viewer).await, json!([]));

    apply_one(
        &s.beta,
        NewMove::adjust_in(
            bolt.id,
            main_location(&s.beta).await?.id,
            d("1"),
            AdjustmentReason::Found,
        ),
    )
    .await?;

    let row = CompanyProduct::for_company(s.beta.id, bolt.id)
        .await?
        .expect("Beta's settings row");
    assert_eq!(row.unit_category_id, bolt.unit_category_id);
    assert!(row.active);
    assert_eq!(used_by(&viewer).await, json!([{ "id": s.beta.id, "name": "Beta" }]));

    Ok(())
}

// --- Main warehouse ----------------------------------------------------------------------------

#[laravel::test]
async fn every_company_gets_a_main_warehouse_with_its_main_location(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    for company in [&s.alpha, &s.beta] {
        let warehouse = main_warehouse(company).await?;
        assert_eq!(warehouse.name, "Main warehouse");
        assert!(warehouse.active);
        let main = main_location(company).await?;
        assert_eq!(
            (main.name.as_str(), main.warehouse_id, main.is_main),
            ("Stock", warehouse.id, true)
        );
        let names = Location::full_names(company.id).await?;
        assert_eq!(names.len(), 1);
        assert_eq!(names[&main.id], "WH/Stock");

        let warehouse_logs = entries("warehouse", warehouse.id).await?;
        let location_logs = entries("location", main.id).await?;
        assert_eq!((warehouse_logs.len(), warehouse_logs[0].event.as_str()), (1, "created"));
        assert_eq!(warehouse_logs[0].company_id, Some(company.id));
        assert_eq!(warehouse_logs[0].user_name, "System");
        assert_eq!(location_logs[0].record_label, "WH/Stock");
        assert_eq!(
            location_logs[0].changes.0,
            [
                change("Name", None, Some("Stock")),
                change("Warehouse", None, Some("Main warehouse")),
                change("Active", None, Some("Yes")),
            ]
        );
    }

    // A second main warehouse in the same company is refused.
    assert!(stock::create_main_warehouse(&s.alpha).await.is_err());

    Ok(())
}

#[laravel::test]
async fn archiving_a_location_reads_as_archived(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;

    audit::transaction(async || update!(shelf { active: false }).await).await?;
    audit::transaction(async || update!(shelf { active: true }).await).await?;

    let events: Vec<String> = entries("location", shelf.id)
        .await?
        .into_iter()
        .map(|log| log.event)
        .collect();
    assert_eq!(events, ["created", "location.archived", "location.restored"]);

    Ok(())
}

#[laravel::test]
async fn location_factories_keep_a_location_in_its_warehouses_company(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let warehouse = create!(Warehouse::factory() { company_id: s.alpha.id }).await?;

    let shelf = Location::factory().in_warehouse(&warehouse).create().await?;
    let recycled = Location::factory().recycle(&s.beta).create().await?;

    assert_eq!((shelf.company_id, shelf.warehouse_id), (s.alpha.id, warehouse.id));
    let beta_warehouse = Warehouse::find_or_fail(recycled.warehouse_id).await?;
    assert_eq!((recycled.company_id, beta_warehouse.company_id), (s.beta.id, s.beta.id));

    Ok(())
}

#[laravel::test]
async fn moves_that_fit_alone_but_not_summed_are_refused(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock_location = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    receive(&s.alpha, &bolt, &stock_location, "99999999999", "1").await?;

    // One more at the same location overflows the level; at another, the company's on hand.
    for to in [&stock_location, &shelf] {
        let more = apply_one(&s.alpha, NewMove::receipt(bolt.id, to.id, d("1"), Some(d("1")))).await;
        assert_eq!(refusal(more).0, "quantity", "into {}", to.name);
    }
    // Two moves that each fit, in one call.
    let both = stock::apply(
        &s.alpha,
        vec![
            NewMove::adjust_out(bolt.id, stock_location.id, d("1"), AdjustmentReason::StockCount),
            NewMove::adjust_in(bolt.id, shelf.id, d("2"), AdjustmentReason::Found),
        ],
    )
    .await;
    assert_eq!(refusal(both).0, "quantity");

    // A transfer keeps the company's on hand, so it fits.
    apply_one(
        &s.alpha,
        NewMove::transfer(bolt.id, stock_location.id, shelf.id, d("5")),
    )
    .await?;
    assert_eq!(moves_of(&bolt).await?.len(), 2);
    assert_eq!(stock::totals(s.alpha.id, bolt.id).await?.0, d("99999999999"));

    Ok(())
}
