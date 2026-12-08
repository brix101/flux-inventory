//! The stock engine's locks against a real database: moves run at the same time, each in its own
//! committed transaction on its own pooled connection, and must queue up instead of overselling
//! or deadlocking. Ignored in the normal run (every other test shares one connection inside a
//! transaction that never commits); `scripts/check-stock-locks.sh` runs it on a throwaway
//! database.
//!
//! Step 1 runs once; steps 2–4 repeat for 20 rounds, because a race that loses only now and then
//! must show up in one run.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::support::{join, put_in_groups};
use app::audit;
use app::models::{AdjustmentReason, Company, CompanyProduct, Location, Product, StockLevel, StockMove, User};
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
