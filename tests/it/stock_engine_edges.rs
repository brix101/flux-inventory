//! The stock engine's edges, written by the tester: half-up average cost, several moves in one
//! call, refusals that leave nothing behind, history visibility, isolation, conversions and the
//! database's own guards.

use crate::support::{
    entries, gamma, join, location, main_location, main_warehouse, manager_of, page_history, product, put_in_groups,
    receive, two_companies,
};
use app::access;
use app::audit;
use app::models::{
    AdjustmentReason, AuditLog, Company, CompanyProduct, Location, MoveKind, Product, StockLevel, StockMove, Unit,
    UnitCategory, User, Warehouse,
};
use app::stock::{self, NewMove};
use laravel::db;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::Value;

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

async fn average_cost(company: &Company, product: &Product) -> laravel::Result<String> {
    Ok(CompanyProduct::for_company(company.id, product.id)
        .await?
        .expect("a settings row")
        .average_cost
        .with_scale(4)
        .to_string())
}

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

async fn settings_entries(company: &Company, product: &Product) -> laravel::Result<Vec<AuditLog>> {
    match CompanyProduct::for_company(company.id, product.id).await? {
        Some(row) => entries("product_settings", row.id).await,
        None => Ok(Vec::new()),
    }
}

async fn move_entries() -> laravel::Result<u64> {
    AuditLog::query()
        .filter(AuditLog::record_type.eq("stock_move"))
        .count()
        .await
}

async fn receive_at(
    company: &Company,
    product: &Product,
    location: &Location,
    quantity: &str,
    cost: Decimal,
) -> laravel::Result<StockMove> {
    Ok(stock::apply(
        company,
        vec![NewMove::receipt(product.id, location.id, d(quantity), Some(cost))],
    )
    .await?
    .remove(0))
}

/// A user in `company` with these default groups only.
async fn member(company: &Company, email: &str, groups: &[&str]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Tess Tester", email: email }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, groups).await?;
    Ok(user)
}

fn record_types(history: &[Value]) -> Vec<String> {
    history
        .iter()
        .map(|entry| entry["recordType"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn fields(history: &[Value], record_type: &str) -> Vec<String> {
    history
        .iter()
        .filter(|entry| entry["recordType"] == record_type)
        .flat_map(|entry| entry["changes"].as_array().cloned().unwrap_or_default())
        .map(|change| change["field"].as_str().unwrap_or_default().to_owned())
        .collect()
}

// --- Average cost arithmetic -------------------------------------------------------------------

#[laravel::test]
async fn an_average_that_lands_on_a_half_rounds_up(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;

    // 1 at 10.0000 and 1 at 10.0001: 10.00005, half-even would give 10.0000.
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &stock_location, "1", "10.0000").await?;
    let second = receive(&s.alpha, &bolt, &stock_location, "1", "10.0001").await?;
    assert_eq!(second.average_cost_after.to_string(), "10.0001");
    assert_eq!(average_cost(&s.alpha, &bolt).await?, "10.0001");

    // 3 at 1 and 1 at 1.0002: 4.0002 / 4 = 1.00005.
    let nut = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    receive(&s.alpha, &nut, &stock_location, "3", "1").await?;
    let second = receive(&s.alpha, &nut, &stock_location, "1", "1.0002").await?;
    assert_eq!(second.average_cost_after.to_string(), "1.0001");

    // 3 at 1 and 1 at 1.0001: 1.000025 rounds down, so the cost doesn't move and no entry is written.
    let washer = product(&s.alpha, "Washer M8", "WA-M8").await?;
    receive(&s.alpha, &washer, &stock_location, "3", "1").await?;
    let second = receive(&s.alpha, &washer, &stock_location, "1", "1.0001").await?;
    assert_eq!(second.average_cost_after.to_string(), "1.0000");
    assert_eq!(second.unit_cost.to_string(), "1.0001");
    assert_eq!(settings_entries(&s.alpha, &washer).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn the_briefs_half_case_three_at_10_and_seven_at_10_00005(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let pcs = Unit::find_or_fail(Unit::PCS).await?;
    let pair = create!(Unit::factory() { name: "Pair", factor: Decimal::from(2) }).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &stock_location, "3", "10.0000").await?;

    // 10.00005 per stock unit can't be typed: at most 4 decimals, and nothing is written.
    let typed = stock::apply(
        &s.alpha,
        vec![NewMove::receipt(
            bolt.id,
            stock_location.id,
            d("7"),
            Some(d("10.00005")),
        )],
    )
    .await;
    assert_eq!(refusal(typed).0, "unit_cost");
    assert_eq!(moves_of(&bolt).await?.len(), 1);

    // 20.0001 a pair is 10.00005 a pcs: half up gives 10.0001 (half-even 10.0000).
    let cost = Unit::price_to_stock(&d("20.0001"), &pair, &pcs)?;
    assert_eq!(cost.to_string(), "10.0001");
    let seven = receive_at(&s.alpha, &bolt, &stock_location, "7", cost).await?;
    // (30 + 70.0007) / 10 = 10.00007.
    assert_eq!(seven.unit_cost.to_string(), "10.0001");
    assert_eq!(seven.average_cost_after.to_string(), "10.0001");
    assert_eq!(seven.quantity_after.to_string(), "10.000");

    Ok(())
}

#[laravel::test]
async fn odd_decimals_average_exactly(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    receive(&s.alpha, &bolt, &stock_location, "0.333", "1.1111").await?;
    // 0.36999630 + 1.48220740 = 1.8522037 over 1.000.
    let second = receive(&s.alpha, &bolt, &stock_location, "0.667", "2.2222").await?;
    assert_eq!(second.average_cost_after.to_string(), "1.8522");
    assert_eq!(second.quantity_after.to_string(), "1.000");
    // (1.8522 + 0.00025) / 3.5 = 0.52927..
    let third = receive(&s.alpha, &bolt, &stock_location, "2.5", "0.0001").await?;
    assert_eq!(third.average_cost_after.to_string(), "0.5293");
    // (3.5 × 0.5293 + 0.001 × 9999.9999) / 3.501 = 11.8525499 / 3.501 = 3.38547..
    let fourth = receive(&s.alpha, &bolt, &stock_location, "0.001", "9999.9999").await?;
    assert_eq!(fourth.average_cost_after.to_string(), "3.3855");
    assert_eq!(fourth.quantity_after.to_string(), "3.501");

    // 1 at 1 and 2 at 2: 5/3 = 1.6666.. rounds to 1.6667.
    let nut = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    receive(&s.alpha, &nut, &stock_location, "1", "1").await?;
    let second = receive(&s.alpha, &nut, &stock_location, "2", "2").await?;
    assert_eq!(second.average_cost_after.to_string(), "1.6667");

    // A receipt at no cost lowers the average; a receipt at the average keeps it.
    let free = receive(&s.alpha, &nut, &stock_location, "3", "0").await?;
    // (3 × 1.6667) / 6 = 0.83335 → 0.8334.
    assert_eq!(free.average_cost_after.to_string(), "0.8334");
    let at_average = stock::apply(
        &s.alpha,
        vec![NewMove::receipt(nut.id, stock_location.id, d("4"), None)],
    )
    .await?
    .remove(0);
    assert_eq!(at_average.unit_cost.to_string(), "0.8334");
    assert_eq!(at_average.average_cost_after.to_string(), "0.8334");

    Ok(())
}

#[laravel::test]
async fn an_opening_cost_typed_by_hand_is_where_moves_start(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    audit::transaction(async || {
        create!(CompanyProduct {
            company_id: s.alpha.id,
            product_id: bolt.id,
            unit_category_id: bolt.unit_category_id,
            average_cost: d("7.5"),
        })
        .await
    })
    .await?;

    let found = stock::apply(
        &s.alpha,
        vec![NewMove::adjust_in(
            bolt.id,
            stock_location.id,
            d("2"),
            AdjustmentReason::Found,
        )],
    )
    .await?
    .remove(0);
    assert_eq!(found.unit_cost.to_string(), "7.5000");
    assert_eq!(found.average_cost_after.to_string(), "7.5000");

    let received = receive(&s.alpha, &bolt, &stock_location, "2", "10").await?;
    assert_eq!(received.average_cost_after.to_string(), "8.7500");

    Ok(())
}

// --- Several moves in one call -----------------------------------------------------------------

#[laravel::test]
async fn several_moves_in_one_call_run_in_order(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let warehouse = main_warehouse(&s.alpha).await?;
    let stock_location = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &warehouse, "Shelf A").await?;
    let bin = location(&s.alpha, &warehouse, "Bin 1").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    let entries_before = move_entries().await?;

    // The higher product id first, the same product twice, and a transfer followed by a take from
    // the destination (stock that only exists because of an earlier move in the same call).
    let written = stock::apply(
        &s.alpha,
        vec![
            NewMove::receipt(nut.id, stock_location.id, d("4"), Some(d("2"))),
            NewMove::receipt(bolt.id, stock_location.id, d("10"), Some(d("10"))),
            NewMove::receipt(bolt.id, shelf.id, d("10"), Some(d("12"))),
            NewMove::transfer(bolt.id, stock_location.id, bin.id, d("6")),
            NewMove::transfer(bolt.id, bin.id, shelf.id, d("6")),
            NewMove::adjust_out(bolt.id, shelf.id, d("16"), AdjustmentReason::Damaged),
            NewMove::transfer(nut.id, stock_location.id, bin.id, d("4")),
        ],
    )
    .await?;

    assert_eq!(written.len(), 7);
    let products: Vec<i64> = written.iter().map(|row| row.product_id).collect();
    assert_eq!(
        products,
        [nut.id, bolt.id, bolt.id, bolt.id, bolt.id, bolt.id, nut.id],
        "in input order"
    );
    let after: Vec<String> = written.iter().map(|row| row.quantity_after.to_string()).collect();
    assert_eq!(
        after,
        ["4.000", "10.000", "20.000", "20.000", "20.000", "4.000", "4.000"]
    );
    let costs: Vec<String> = written.iter().map(|row| row.average_cost_after.to_string()).collect();
    assert_eq!(
        costs,
        [
            "2.0000", "10.0000", "11.0000", "11.0000", "11.0000", "11.0000", "2.0000"
        ]
    );
    let unit_costs: Vec<String> = written.iter().map(|row| row.unit_cost.to_string()).collect();
    assert_eq!(
        unit_costs,
        [
            "2.0000", "10.0000", "12.0000", "11.0000", "11.0000", "11.0000", "2.0000"
        ]
    );

    assert_eq!(level(&stock_location, &bolt).await?, Some(d("4")));
    assert_eq!(level(&bin, &bolt).await?, Some(d("0")));
    assert_eq!(level(&shelf, &bolt).await?, Some(d("0")));
    assert_eq!(level(&stock_location, &nut).await?, Some(d("0")));
    assert_eq!(level(&bin, &nut).await?, Some(d("4")));
    assert_eq!(stock::totals(s.alpha.id, bolt.id).await?.0, d("4"));
    assert_eq!(average_cost(&s.alpha, &bolt).await?, "11.0000");
    assert_eq!(average_cost(&s.alpha, &nut).await?, "2.0000");

    // One entry per move, and one cost entry per product even with two receipts.
    assert_eq!(move_entries().await? - entries_before, 7);
    let bolt_cost = settings_entries(&s.alpha, &bolt).await?;
    assert_eq!(bolt_cost.len(), 1);
    assert_eq!(bolt_cost[0].changes.0.len(), 1);
    assert_eq!(bolt_cost[0].changes.0[0].field, "Average cost");
    assert_eq!(bolt_cost[0].changes.0[0].old.as_deref(), Some("0.00"));
    assert_eq!(bolt_cost[0].changes.0[0].new.as_deref(), Some("11.00"));
    assert_eq!(settings_entries(&s.alpha, &nut).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn taking_stock_before_the_move_that_brings_it_is_refused(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    let refused = stock::apply(
        &s.alpha,
        vec![
            NewMove::transfer(bolt.id, shelf.id, stock_location.id, d("1")),
            NewMove::receipt(bolt.id, shelf.id, d("5"), Some(d("1"))),
        ],
    )
    .await;
    assert_eq!(
        refusal(refused),
        ("quantity".to_owned(), "Only 0 pcs available at WH/Shelf A.".to_owned())
    );
    assert!(moves_of(&bolt).await?.is_empty());
    assert!(
        StockLevel::query().get().await?.is_empty(),
        "no empty level rows left behind"
    );
    assert!(CompanyProduct::for_company(s.alpha.id, bolt.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_refusal_late_in_a_call_leaves_nothing_of_any_product(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    let delivery =
        create!(Product::factory().service() { name: "Delivery", sku: "SVC-DEL", owner_company: &s.alpha }).await?;
    let before = AuditLog::query().count().await?;

    let calls: Vec<(Vec<NewMove>, &str)> = vec![
        (
            vec![
                NewMove::receipt(bolt.id, stock_location.id, d("5"), Some(d("3"))),
                NewMove::receipt(delivery.id, stock_location.id, d("1"), None),
            ],
            "product_id",
        ),
        (
            vec![
                NewMove::receipt(bolt.id, stock_location.id, d("5"), Some(d("3"))),
                NewMove::receipt(nut.id, beta_stock.id, d("1"), Some(d("1"))),
            ],
            "to_location_id",
        ),
        (
            vec![
                NewMove::receipt(nut.id, stock_location.id, d("5"), Some(d("3"))),
                NewMove::adjust_out(bolt.id, stock_location.id, d("1"), AdjustmentReason::Other),
            ],
            "note",
        ),
        (
            vec![
                NewMove::receipt(nut.id, stock_location.id, d("5"), Some(d("3"))),
                NewMove::receipt(bolt.id, stock_location.id, d("5"), Some(d("3"))),
                NewMove::adjust_out(bolt.id, stock_location.id, d("5.001"), AdjustmentReason::Scrap),
            ],
            "quantity",
        ),
    ];
    for (moves, field) in calls {
        assert_eq!(refusal(stock::apply(&s.alpha, moves).await).0, field);
    }

    assert!(StockMove::query().get().await?.is_empty());
    assert!(StockLevel::query().get().await?.is_empty());
    for product in [&bolt, &nut, &delivery] {
        assert!(CompanyProduct::for_company(s.alpha.id, product.id).await?.is_none());
    }
    assert_eq!(
        AuditLog::query().count().await?,
        before,
        "no history from a refused call"
    );

    Ok(())
}

// --- Reserved and quantity after ---------------------------------------------------------------

#[laravel::test]
async fn reserved_stock_can_be_left_but_never_taken(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &stock_location, "5", "1").await?;
    let mut row = StockLevel::query()
        .filter(StockLevel::location_id.eq(stock_location.id) & StockLevel::product_id.eq(bolt.id))
        .first_or_fail()
        .await?;
    update!(row { reserved: d("2") }).await?;

    // Exactly what is available goes; the reserved 2 stay.
    stock::apply(
        &s.alpha,
        vec![NewMove::transfer(bolt.id, stock_location.id, shelf.id, d("3"))],
    )
    .await?;
    let row = StockLevel::find_or_fail(row.id).await?;
    assert_eq!((row.quantity.clone(), row.reserved.clone()), (d("2"), d("2")));

    let more = stock::apply(
        &s.alpha,
        vec![NewMove::adjust_out(
            bolt.id,
            stock_location.id,
            d("0.001"),
            AdjustmentReason::LostOrStolen,
        )],
    )
    .await;
    assert_eq!(refusal(more).1, "Only 0 pcs available at WH/Stock.");
    // Reserved stock elsewhere doesn't block a receipt into this location.
    receive(&s.alpha, &bolt, &stock_location, "1", "1").await?;
    assert_eq!(level(&stock_location, &bolt).await?, Some(d("3")));

    Ok(())
}

#[laravel::test]
async fn quantity_after_counts_every_location_of_this_company_only(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let north = audit::transaction(async || {
        create!(Warehouse {
            company_id: s.alpha.id,
            name: "North",
            code: "NW"
        })
        .await
    })
    .await?;
    let north_stock = location(&s.alpha, &north, "Stock").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    // Beta's stock of the same product never counts in Alpha's.
    receive(&s.beta, &bolt, &main_location(&s.beta).await?, "100", "50").await?;

    let a = receive(&s.alpha, &bolt, &stock_location, "5", "2").await?;
    let b = receive(&s.alpha, &bolt, &north_stock, "3", "4").await?;
    let c = stock::apply(
        &s.alpha,
        vec![NewMove::transfer(bolt.id, stock_location.id, north_stock.id, d("2"))],
    )
    .await?
    .remove(0);
    let e = stock::apply(
        &s.alpha,
        vec![NewMove::adjust_out(
            bolt.id,
            north_stock.id,
            d("1.5"),
            AdjustmentReason::Expired,
        )],
    )
    .await?
    .remove(0);

    let after: Vec<String> = [&a, &b, &c, &e]
        .iter()
        .map(|row| row.quantity_after.to_string())
        .collect();
    assert_eq!(after, ["5.000", "8.000", "8.000", "6.500"]);
    // (5 × 2 + 3 × 4) / 8 = 2.75; Beta's 50 never mixes in.
    assert_eq!(b.average_cost_after.to_string(), "2.7500");
    assert_eq!(e.average_cost_after.to_string(), "2.7500");
    assert_eq!(stock::totals(s.alpha.id, bolt.id).await?, (d("6.5"), d("0")));
    assert_eq!(stock::totals(s.beta.id, bolt.id).await?, (d("100"), d("0")));
    assert_eq!(average_cost(&s.beta, &bolt).await?, "50.0000");

    Ok(())
}

// --- History -----------------------------------------------------------------------------------

#[laravel::test]
async fn move_entries_never_carry_a_cost(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    stock::apply(
        &s.alpha,
        vec![
            NewMove::receipt(bolt.id, stock_location.id, d("10"), Some(d("123.4567"))),
            NewMove::transfer(bolt.id, stock_location.id, shelf.id, d("1")),
            NewMove::adjust_out(bolt.id, shelf.id, d("1"), AdjustmentReason::Other).with_note("Dropped it"),
            NewMove::adjust_in(bolt.id, shelf.id, d("2"), AdjustmentReason::StockCount),
        ],
    )
    .await?;

    let logs = AuditLog::query()
        .filter(AuditLog::record_type.eq("stock_move"))
        .order_by(AuditLog::id)
        .get()
        .await?;
    assert_eq!(logs.len(), 4);
    let allowed = ["Quantity", "From", "To", "Reason", "Note"];
    for log in &logs {
        for change in &log.changes.0 {
            assert!(allowed.contains(&change.field.as_str()), "{}", change.field);
            for value in [&change.old, &change.new].into_iter().flatten() {
                assert!(!value.contains("123.4567"), "the cost leaks in {value}");
            }
        }
    }
    let events: Vec<&str> = logs.iter().map(|log| log.event.as_str()).collect();
    assert_eq!(
        events,
        [
            "stock.received",
            "stock.transferred",
            "stock.adjusted",
            "stock.adjusted"
        ]
    );

    Ok(())
}

#[laravel::test]
async fn a_large_quantity_reads_plainly_in_history_and_refusals(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    let received = receive(&s.alpha, &bolt, &stock_location, "1000", "1").await?;
    let logs = entries("stock_move", received.id).await?;
    assert_eq!(logs[0].changes.0[0].new.as_deref(), Some("1000 pcs"));

    let refused = stock::apply(
        &s.alpha,
        vec![NewMove::adjust_out(
            bolt.id,
            stock_location.id,
            d("1001"),
            AdjustmentReason::Scrap,
        )],
    )
    .await;
    assert_eq!(refusal(refused).1, "Only 1000 pcs available at WH/Stock.");

    Ok(())
}

#[laravel::test]
async fn the_cost_change_shows_only_to_those_who_see_costs(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = manager_of(&s.alpha, "Ivy Manager", "ivy@edges.test").await?;
    let clerk = member(&s.alpha, "clerk@edges.test", &["inventory_user"]).await?;
    let auditor = member(
        &s.alpha,
        "auditor@edges.test",
        &[access::ADMINISTRATOR, "inventory_user"],
    )
    .await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "10", "12.3456").await?;
    let url = format!("/alpha/products/{}", bolt.id);

    let seen = page_history(&app, &manager, url.clone()).await;
    assert!(record_types(&seen).contains(&"stock_move".to_owned()));
    assert_eq!(fields(&seen, "product_settings"), ["Average cost"]);

    let hidden = page_history(&app, &clerk, url).await;
    assert!(
        record_types(&hidden).contains(&"stock_move".to_owned()),
        "moves show without products:edit"
    );
    assert!(
        !record_types(&hidden).contains(&"product_settings".to_owned()),
        "a cost-only entry is left out"
    );
    let text = serde_json::to_string(&hidden).expect("json");
    assert!(!text.contains("12.3456"), "no cost anywhere in the history");

    // The Audit log hides it too.
    let page = app
        .get("/alpha/settings/audit")
        .acting_as(&auditor)
        .await
        .assert_ok()
        .assert_inertia();
    let rows = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows");
    assert!(record_types(&rows).contains(&"stock_move".to_owned()));
    assert!(!serde_json::to_string(&rows).expect("json").contains("12.3456"));

    Ok(())
}

// --- Isolation ---------------------------------------------------------------------------------

#[laravel::test]
async fn beta_never_sees_alphas_moves_or_levels(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@edges.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "7", "3").await?;

    assert_eq!(stock::totals(s.beta.id, bolt.id).await?, (d("0"), d("0")));
    assert!(CompanyProduct::for_company(s.beta.id, bolt.id).await?.is_none());

    let history = page_history(&app, &ben, format!("/beta/products/{}", bolt.id)).await;
    let types = record_types(&history);
    assert!(!types.contains(&"stock_move".to_owned()), "{types:?}");
    assert!(!types.contains(&"product_settings".to_owned()), "{types:?}");

    let page = app
        .get("/beta/settings/audit")
        .acting_as(&ben)
        .await
        .assert_ok()
        .assert_inertia();
    let rows = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows");
    let types = record_types(&rows);
    assert!(!types.contains(&"stock_move".to_owned()), "{types:?}");

    Ok(())
}

#[laravel::test]
async fn gamma_gets_its_own_main_warehouse(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let gamma = gamma().await?;

    let warehouse = main_warehouse(&gamma).await?;
    let main = main_location(&gamma).await?;
    assert_eq!(
        (warehouse.name.as_str(), warehouse.code.as_str()),
        ("Main warehouse", "WH")
    );
    assert_eq!(
        (main.name.as_str(), main.warehouse_id, main.company_id),
        ("Stock", warehouse.id, gamma.id)
    );
    for company in [&s.alpha, &s.beta] {
        assert_ne!(main_location(company).await?.id, main.id);
    }
    let count = Location::query()
        .filter(Location::company_id.eq(gamma.id))
        .count()
        .await?;
    assert_eq!(count, 1);

    Ok(())
}

// --- The database's guards ---------------------------------------------------------------------

#[laravel::test]
async fn the_database_keeps_locations_and_codes_in_shape(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let warehouse = main_warehouse(&s.alpha).await?;
    let north = create!(Warehouse {
        company_id: s.alpha.id,
        name: "North",
        code: "A1B2C3D4"
    })
    .await?;

    for code in ["A1B2C3D45", "nw", "N W", "NÖ"] {
        let bad = create!(Warehouse {
            company_id: s.alpha.id,
            name: "Bad",
            code: code
        })
        .await;
        // Nine characters overflow the column before the check runs.
        assert!(bad.is_err(), "code {code:?}");
    }

    // The same name in another warehouse is fine; in the same one, any case clashes.
    create!(Location {
        company_id: s.alpha.id,
        warehouse_id: north.id,
        name: "Stock"
    })
    .await?;
    for name in ["stock", "STOCK", "sToCk"] {
        let clash = create!(Location {
            company_id: s.alpha.id,
            warehouse_id: warehouse.id,
            name: name
        })
        .await;
        assert!(clash.is_err_and(|error| db::is_unique_violation(&error)), "{name}");
    }

    // One main location per company, even in another warehouse.
    let second_main = create!(Location {
        company_id: s.alpha.id,
        warehouse_id: north.id,
        name: "Main too",
        is_main: true
    })
    .await;
    assert!(second_main.is_err_and(|error| db::is_unique_violation(&error)));

    // Reserved can't be raised above the quantity on an existing level.
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &main_location(&s.alpha).await?, "2", "1").await?;
    let mut row = StockLevel::query()
        .filter(StockLevel::product_id.eq(bolt.id))
        .first_or_fail()
        .await?;
    let over = update!(row { reserved: d("2.001") }).await;
    assert!(over.is_err_and(|error| db::is_check_violation(&error)));

    Ok(())
}

#[laravel::test]
async fn the_database_refuses_a_move_or_level_pointing_across_companies(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let alpha_stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;

    // Beta's location as the source of Alpha's move.
    let from_beta = create!(StockMove {
        company_id: s.alpha.id,
        product_id: bolt.id,
        kind: MoveKind::Transfer,
        from_location_id: Some(beta_stock.id),
        to_location_id: Some(alpha_stock.id),
        quantity: d("1"),
        unit_cost: d("1"),
        average_cost_after: d("1"),
        quantity_after: d("1"),
    })
    .await;
    assert!(from_beta.is_err_and(|error| db::is_foreign_key_violation(&error)));

    // A Beta-company level at Alpha's location.
    let crossed = create!(StockLevel {
        company_id: s.beta.id,
        product_id: bolt.id,
        location_id: alpha_stock.id
    })
    .await;
    assert!(crossed.is_err_and(|error| db::is_foreign_key_violation(&error)));

    // Moving an Alpha location into Beta's warehouse.
    let mut moved = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    let beta_warehouse = main_warehouse(&s.beta).await?;
    let result = update!(moved {
        warehouse_id: beta_warehouse.id
    })
    .await;
    match &result {
        Ok(_) => panic!("moved into Beta's warehouse"),
        Err(error) => assert!(db::is_foreign_key_violation(error), "{error}"),
    }

    Ok(())
}

// --- Units -------------------------------------------------------------------------------------

#[laravel::test]
async fn conversions_round_half_up_at_the_edge(_app: Application) -> laravel::Result<()> {
    let kg = Unit::find_or_fail(Unit::KG).await?;
    let litre = Unit::find_or_fail(Unit::LITRE).await?;
    let gram = create!(Unit {
        unit_category_id: UnitCategory::WEIGHT,
        name: "g",
        factor: d("0.001")
    })
    .await?;
    let pcs = Unit::find_or_fail(Unit::PCS).await?;
    let pair = create!(Unit::factory() { name: "Pair", factor: Decimal::from(2) }).await?;
    let dozen = create!(Unit::factory() { name: "Dozen", factor: Decimal::from(12) }).await?;

    // 0.5 g is 0.0005 kg: half up keeps it (0.001); half-even would round it to 0 and refuse it.
    assert_eq!(Unit::to_stock(&d("0.5"), &gram, &kg)?.to_string(), "0.001");
    let (field, message) = refusal(Unit::to_stock(&d("0.4999"), &gram, &kg));
    assert_eq!(
        (field.as_str(), message.as_str()),
        ("quantity", "That is less than 0.001 kg.")
    );
    // 1.0001 a pair is 0.50005 a pcs.
    assert_eq!(Unit::price_to_stock(&d("1.0001"), &pair, &pcs)?.to_string(), "0.5001");
    // 0.0001 a dozen is 0.0000083.. a pcs: it rounds to 0, a free item, not a refusal.
    assert_eq!(Unit::price_to_stock(&d("0.0001"), &dozen, &pcs)?.to_string(), "0.0000");
    // 1 pcs is 0.0833.. of a dozen: 0.083.
    assert_eq!(Unit::to_stock(&d("1"), &pcs, &dozen)?.to_string(), "0.083");
    // The same unit converts to itself.
    assert_eq!(Unit::to_stock(&d("2.5"), &kg, &kg)?.to_string(), "2.500");

    assert_eq!(refusal(Unit::to_stock(&d("1"), &litre, &kg)).0, "unit_id");
    assert_eq!(refusal(Unit::price_to_stock(&d("1"), &gram, &litre)).0, "unit_id");

    Ok(())
}

// --- Very large values -------------------------------------------------------------------------

#[laravel::test]
async fn a_quantity_too_large_to_store_is_refused_as_input(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    let huge = stock::apply(
        &s.alpha,
        vec![NewMove::receipt(
            bolt.id,
            stock_location.id,
            d("100000000000"),
            Some(d("1")),
        )],
    )
    .await;
    assert_eq!(refusal(huge).0, "quantity");

    // Two receipts that fit alone but not together at one location.
    receive(&s.alpha, &bolt, &stock_location, "99999999999", "0").await?;
    let overflow = stock::apply(
        &s.alpha,
        vec![NewMove::receipt(bolt.id, stock_location.id, d("1"), Some(d("0")))],
    )
    .await;
    assert_eq!(refusal(overflow).0, "quantity");

    Ok(())
}

#[laravel::test]
async fn a_unit_cost_too_large_to_store_is_refused_as_input(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock_location = main_location(&s.alpha).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    let huge = stock::apply(
        &s.alpha,
        vec![NewMove::receipt(
            bolt.id,
            stock_location.id,
            d("1"),
            Some(d("10000000000")),
        )],
    )
    .await;
    assert_eq!(refusal(huge).0, "unit_cost");

    Ok(())
}
