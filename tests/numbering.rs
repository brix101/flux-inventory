mod support;

use std::collections::HashSet;

use app::models::Company;
use app::numbering;
use laravel::db;
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use support::two_companies;

async fn next(company: &Company, code: &str) -> laravel::Result<String> {
    db::transaction(async |_| numbering::next(company, code).await).await
}

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

#[laravel::test]
async fn numbers_start_at_one_and_go_up(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    assert_eq!(next(&s.alpha, "QT").await?, "QT-2026-00001");
    assert_eq!(next(&s.alpha, "QT").await?, "QT-2026-00002");
    assert_eq!(next(&s.alpha, "QT").await?, "QT-2026-00003");

    Ok(())
}

#[laravel::test]
async fn each_company_and_code_counts_on_its_own(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    assert_eq!(next(&s.alpha, "QT").await?, "QT-2026-00001");
    assert_eq!(next(&s.alpha, "QT").await?, "QT-2026-00002");
    assert_eq!(next(&s.beta, "QT").await?, "QT-2026-00001");
    assert_eq!(next(&s.alpha, "PO").await?, "PO-2026-00001");
    assert_eq!(next(&s.alpha, "QT").await?, "QT-2026-00003");

    Ok(())
}

#[laravel::test]
async fn a_new_year_starts_again_in_the_companys_timezone(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    assert_eq!(next(&s.alpha, "QT").await?, "QT-2026-00001");
    assert_eq!(next(&s.alpha, "QT").await?, "QT-2026-00002");

    // 20:00 UTC on 31 December is already 1 January 04:00 in Manila (the factory's timezone).
    app.travel_to(at("2026-12-31T20:00:00Z"));
    assert_eq!(next(&s.alpha, "QT").await?, "QT-2027-00001");

    Ok(())
}

#[laravel::test]
async fn a_rolled_back_save_gives_its_number_back(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    let failed: laravel::Result<()> = db::transaction(async |_| {
        numbering::next(&s.alpha, "QT").await?;
        Err(laravel::abort(422))
    })
    .await;
    assert!(failed.is_err());

    assert_eq!(next(&s.alpha, "QT").await?, "QT-2026-00001");

    Ok(())
}

#[laravel::test]
async fn numbers_fetched_at_the_same_time_are_all_different(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    // Each task runs its own transaction. The test harness gives a test a single database
    // connection, so these run one after another here: this checks that every transaction
    // gets its own number, not that Postgres blocks a second caller. That needs two real
    // connections (see the Sprint 5 locking note in docs/decisions/framework-spikes.md).
    let handles: Vec<_> = (0..50)
        .map(|_| {
            let company = s.alpha.clone();
            task::spawn(async move { next(&company, "QT").await })
        })
        .collect();

    let mut numbers = HashSet::new();
    for handle in handles {
        numbers.insert(handle.await??);
    }

    assert_eq!(numbers.len(), 50);
    assert!(numbers.contains("QT-2026-00001"));
    assert!(numbers.contains("QT-2026-00050"));

    Ok(())
}
