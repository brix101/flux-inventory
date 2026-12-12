//! The stock engine's locks against a real database: moves run at the same time, each in its own
//! committed transaction on its own pooled connection, and must queue up instead of overselling
//! or deadlocking. Ignored in the normal run (every other test shares one connection inside a
//! transaction that never commits); `scripts/check-stock-locks.sh` runs it on a throwaway
//! database.
//!
//! Step 1 runs once; steps 2–4 repeat for 20 rounds, because a race that loses only now and then
//! must show up in one run. Step 5 (receiving against a PO, Sprint 15) has its own test and rounds.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::support::{approved_po, join, po_line, po_lines, put_in_groups, receive_po, supplier};
use app::audit;
use app::models::{
    AdjustmentReason, Company, CompanyProduct, Location, PoState, Product, PurchaseOrder, Receipt, StockLevel,
    StockMove, User,
};
use app::receiving::{self, SeenReceived};
use app::stock::{self, NewMove};
use app::{access, testing};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::task;
use laravel::testing::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::json;

const ROUNDS: usize = 20;
/// How long step 1 holds a product's settings row.
const HOLD: Duration = Duration::from_millis(800);
/// How long step 1 waits for the holder to take the lock.
const LOCK_DEADLINE: Duration = Duration::from_secs(10);

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// The field and message of a refusal; panics on any other error, such as a database error.
fn refusal(error: &laravel::Error) -> (String, String) {
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("not a validation error: {error:#}"));
    let (field, messages) = invalid.errors().first().expect("an error");
    (field.clone(), messages[0].clone())
}

async fn level(location: &Location, product: &Product) -> laravel::Result<Decimal> {
    Ok(StockLevel::query()
        .filter(StockLevel::location_id.eq(location.id) & StockLevel::product_id.eq(product.id))
        .first()
        .await?
        .map(|level| level.quantity)
        .unwrap_or_default())
}

async fn new_location(company: &Company, name: String) -> laravel::Result<Location> {
    let main = Location::main_of(company.id).await?;
    audit::transaction(async || {
        create!(Location {
            company_id: company.id,
            warehouse_id: main.warehouse_id,
            name: name,
        })
        .await
    })
    .await
}

#[laravel::test(app = testing::real_database)]
#[ignore = "needs a real database: run scripts/check-stock-locks.sh"]
async fn concurrent_moves_queue_up_on_a_real_database(app: Application) -> laravel::Result<()> {
    testing::ensure_throwaway_database().await?;
    let company = create!(Company::factory() { name: "Locks", code: "locks" }).await?;
    access::create_default_groups(&company).await?;
    let main = stock::create_main_warehouse(&company).await?;
    let manager = create!(User::factory() { name: "Lock Manager", email: "locks@flux.test" }).await?;
    join(&company, &manager).await?;
    put_in_groups(&company, &manager, &["inventory_manager"]).await?;

    // (1) A move waits while another transaction holds the product's settings row.
    let product = create!(Product::factory() { sku: "LOCK-WAIT", owner_company: &company }).await?;
    stock::apply(
        &company,
        vec![NewMove::receipt(product.id, main.id, d("5"), Some(d("2")))],
    )
    .await?;
    let locked = Arc::new(AtomicBool::new(false));
    let holder = {
        let (locked, company_id, product_id) = (Arc::clone(&locked), company.id, product.id);
        task::spawn(audit::transaction(async move || {
            CompanyProduct::query()
                .filter(CompanyProduct::company_id.eq(company_id) & CompanyProduct::product_id.eq(product_id))
                .lock_for_update()
                .first_or_fail()
                .await?;
            locked.store(true, Ordering::SeqCst);
            task::sleep(HOLD).await;
            Ok(())
        }))
    };
    let deadline = Instant::now() + LOCK_DEADLINE;
    while !locked.load(Ordering::SeqCst) {
        if holder.is_finished() {
            holder.await.expect("the task ran")?;
            panic!("the holder never took the lock");
        }
        assert!(Instant::now() < deadline, "the holder never took the lock");
        task::sleep(Duration::from_millis(5)).await;
    }
    let started = Instant::now();
    stock::apply(
        &company,
        vec![NewMove::adjust_out(
            product.id,
            main.id,
            d("1"),
            AdjustmentReason::Damaged,
        )],
    )
    .await?;
    let waited = started.elapsed();
    holder.await.expect("the task ran")?;
    assert!(waited >= HOLD / 2, "the move didn't wait for the lock: {waited:?}");
    assert_eq!(level(&main, &product).await?, d("4"));

    for round in 1..=ROUNDS {
        // (2) Ten transfers of 5 out of a location holding exactly 5: one wins, nine are refused.
        let product = create!(Product::factory() { sku: format!("LOCK-{round}"), owner_company: &company }).await?;
        let shelf = new_location(&company, format!("Shelf {round}")).await?;
        stock::apply(
            &company,
            vec![NewMove::receipt(product.id, main.id, d("5"), Some(d("2")))],
        )
        .await?;

        let handles: Vec<_> = (0..10)
            .map(|_| {
                let company = company.clone();
                let (product_id, from, to) = (product.id, main.id, shelf.id);
                task::spawn(async move {
                    stock::apply(&company, vec![NewMove::transfer(product_id, from, to, d("5"))]).await
                })
            })
            .collect();
        let mut won = 0;
        for handle in handles {
            match handle.await.expect("the task ran") {
                Ok(_) => won += 1,
                Err(error) => assert_eq!(
                    refusal(&error),
                    ("quantity".to_owned(), "Only 0 pcs available at WH/Stock.".to_owned()),
                    "round {round}"
                ),
            }
        }
        assert_eq!(won, 1, "round {round}: exactly one transfer wins");
        assert!(level(&main, &product).await?.is_zero(), "round {round}");
        assert_eq!(level(&shelf, &product).await?, d("5"), "round {round}");
        let transfers = StockMove::query()
            .filter(StockMove::product_id.eq(product.id) & StockMove::from_location_id.eq(main.id))
            .count()
            .await?;
        assert_eq!(transfers, 1, "round {round}: one move");

        // (3) Two two-product moves given in opposite order both go through: no deadlock.
        let other = create!(Product::factory() { sku: format!("LOCK-{round}-B"), owner_company: &company }).await?;
        stock::apply(
            &company,
            vec![
                NewMove::receipt(product.id, shelf.id, d("5"), Some(d("2"))),
                NewMove::receipt(other.id, shelf.id, d("10"), Some(d("3"))),
            ],
        )
        .await?;
        let both = |first: i64, second: i64| {
            let company = company.clone();
            let (from, to) = (shelf.id, main.id);
            task::spawn(async move {
                stock::apply(
                    &company,
                    vec![
                        NewMove::transfer(first, from, to, d("1")),
                        NewMove::transfer(second, from, to, d("1")),
                    ],
                )
                .await
            })
        };
        let forward = both(product.id, other.id);
        let backward = both(other.id, product.id);
        forward.await.expect("the task ran")?;
        backward.await.expect("the task ran")?;
        assert_eq!(level(&shelf, &product).await?, d("8"), "round {round}");
        assert_eq!(level(&shelf, &other).await?, d("8"), "round {round}");
        assert_eq!(level(&main, &other).await?, d("2"), "round {round}");

        // (4) Archiving a location through the real handler while a receipt goes into it: one of
        // them wins, and an archived location never holds stock.
        let spare = new_location(&company, format!("Spare {round}")).await?;
        let spare_id = spare.id;
        let archiving = {
            let (app, manager) = (app.clone(), manager.clone());
            let url = format!("/{}/locations/{spare_id}/archive", company.code);
            task::spawn(async move {
                let response = app.post(url).acting_as(&manager).json(json!({})).await;
                (response.status().as_u16(), response.text())
            })
        };
        let receiving = {
            let company = company.clone();
            let product_id = product.id;
            task::spawn(async move {
                stock::apply(
                    &company,
                    vec![NewMove::receipt(product_id, spare_id, d("1"), Some(d("2")))],
                )
                .await
            })
        };
        let (status, body) = archiving.await.expect("the task ran");
        let received = receiving.await.expect("the task ran");
        match (status, &received) {
            (302 | 303, Err(error)) => assert_eq!(
                refusal(error),
                ("to_location_id".to_owned(), format!("WH/Spare {round} is archived."))
            ),
            (422, Ok(_)) => assert!(body.contains("\"location\""), "round {round}: {body}"),
            _ => panic!("round {round}: exactly one wins, got {status} {body} and {received:?}"),
        }
        let spare = Location::find_or_fail(spare_id).await?;
        let held = level(&spare, &product).await?;
        assert!(
            spare.active || held.is_zero(),
            "round {round}: archived with {held} in it"
        );
        assert_eq!(spare.active, received.is_ok(), "round {round}");
    }

    Ok(())
}

/// The RCPT counter of the company: the next number it would hand out (1 before the first).
async fn receipt_counter(company: &Company) -> laravel::Result<i64> {
    let company_id = company.id;
    Ok(laravel::db::query!(
        "select coalesce(max(next_number), 1)::bigint from document_sequences \
         where company_id = {company_id} and prefix like 'rcpt%'"
    )
    .scalar::<i64>()
    .await?
    .unwrap_or(1))
}

/// The refusals a losing receipt may get, in the order `receiving` checks them under the PO lock:
/// the winner made the PO received, the page went stale (the winner changed the line's received
/// quantity), or the line has no room left.
fn is_receipt_refusal(field: &str, message: &str, order: &PurchaseOrder) -> bool {
    let number = &order.number;
    (field == "state"
        && (message == format!("{number} is already received.")
            || message == format!("Someone received against {number} since you opened this page. Reload to see it.")))
        || (field == "lines.0.quantity"
            && message == "At most 10 pcs can be received (10 pcs ordered); 6 pcs already received.")
}

#[laravel::test(app = testing::real_database)]
#[ignore = "needs a real database: run scripts/check-stock-locks.sh"]
async fn concurrent_po_receipts_queue_up_on_a_real_database(app: Application) -> laravel::Result<()> {
    testing::ensure_throwaway_database().await?;
    let company = create!(Company::factory() { name: "Receiving locks", code: "recvlocks" }).await?;
    access::create_default_groups(&company).await?;
    let main = stock::create_main_warehouse(&company).await?;
    let receiver = create!(User::factory() { name: "Lock Receiver", email: "recvlocks@flux.test" }).await?;
    join(&company, &receiver).await?;
    put_in_groups(&company, &receiver, &["inventory_manager"]).await?;
    let acme = supplier(&company, "Acme Locks").await?;
    assert!(company.receipt_tolerance.is_zero(), "tolerance 0");
    let (mut post_won, mut engine_won) = (0, 0);

    for round in 1..=ROUNDS {
        // (5) Two receipts for the last 4 of a line of 10, each sending what its page showed: one
        // wins, the other is refused. Odd rounds race the Receive page's POST against the engine,
        // even rounds two engine calls.
        let product = create!(Product::factory() { sku: format!("RECV-{round}"), owner_company: &company }).await?;
        let order = approved_po(&company, &acme, &receiver, vec![po_line(&product, "10", "2")]).await?;
        receive_po(&company, &order, &["6"]).await?;
        let line = po_lines(&order).await?.remove(0);
        assert_eq!(line.received_quantity, d("6"), "round {round}");
        let seen: SeenReceived = [(line.id, line.received_quantity.clone())].into();
        let counter = receipt_counter(&company).await?;
        let on_hand = level(&main, &product).await?;
        assert_eq!(on_hand, d("6"), "round {round}");

        let engine = || {
            let (company, seen) = (company.clone(), seen.clone());
            let (order_id, location_id, line_id) = (order.id, main.id, line.id);
            task::spawn(async move {
                let input = receiving::ReceiveInput {
                    location_id,
                    supplier_reference: None,
                    notes: None,
                    lines: vec![(line_id, d("4"))],
                };
                receiving::receive_from_page(&company, order_id, input, &seen).await
            })
        };
        let refused_right = |error: &laravel::Error, who: &str| {
            let (field, message) = refusal(error);
            assert!(
                is_receipt_refusal(&field, &message, &order),
                "round {round}: {who} was refused with {field}: {message}"
            );
        };
        if round % 2 == 0 {
            // Two engine calls: the evenly matched race.
            let (first, second) = (engine(), engine());
            let first = first.await.expect("the task ran");
            let second = second.await.expect("the task ran");
            match (&first, &second) {
                (Ok(_), Err(error)) | (Err(error), Ok(_)) => refused_right(error, "an engine receipt"),
                _ => panic!("round {round}: exactly one wins, got {first:?} and {second:?}"),
            }
        } else {
            // The Receive page's POST (permission, input rules, handler) against the engine.
            let posting = {
                let (app, receiver) = (app.clone(), receiver.clone());
                let url = format!("/{}/purchase-orders/{}/receipts", company.code, order.id);
                let body = json!({
                    "location_id": main.id,
                    "supplier_reference": null,
                    "notes": null,
                    "lines": [{ "id": line.id, "quantity": "4", "received": line.received_quantity }],
                });
                task::spawn(async move {
                    let response = app.post(url).acting_as(&receiver).json(body).await;
                    (response.status().as_u16(), response.text())
                })
            };
            let received = engine();
            let (status, body) = posting.await.expect("the task ran");
            let received = received.await.expect("the task ran");
            match (status, &received) {
                (302 | 303, Err(error)) => {
                    post_won += 1;
                    refused_right(error, "the engine's receipt");
                }
                (422, Ok(_)) => {
                    engine_won += 1;
                    let errors: serde_json::Value = serde_json::from_str(&body).expect("a JSON body");
                    let refused = errors["errors"].as_object().is_some_and(|errors| {
                        errors.iter().any(|(field, messages)| {
                            messages[0]
                                .as_str()
                                .is_some_and(|message| is_receipt_refusal(field, message, &order))
                        })
                    });
                    assert!(refused, "round {round}: the POST was refused with {body}");
                }
                _ => panic!("round {round}: exactly one wins, got {status} {body} and {received:?}"),
            }
        }

        let line = po_lines(&order).await?.remove(0);
        assert_eq!(line.received_quantity, d("10"), "round {round}");
        let order = PurchaseOrder::find_or_fail(order.id).await?;
        assert_eq!(order.state, PoState::Received, "round {round}");
        let receipts = Receipt::query()
            .filter(Receipt::purchase_order_id.eq(order.id))
            .count()
            .await?;
        assert_eq!(receipts, 2, "round {round}: the first receipt and one of the two");
        assert_eq!(
            receipt_counter(&company).await?,
            counter + 1,
            "round {round}: one RCPT number taken"
        );
        assert_eq!(
            level(&main, &product).await?,
            d("10"),
            "round {round}: 4 more on hand, not 8"
        );
    }
    eprintln!("PO receipt race, POST against engine: the POST won {post_won} rounds, the engine {engine_won}.");

    Ok(())
}
