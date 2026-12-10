use std::collections::HashSet;

use crate::support::two_companies;
use app::models::Company;
use app::numbering;
use laravel::db;
use laravel::model::create;
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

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

    assert_eq!(next(&s.alpha, "QT").await?, "QT2600001");
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600002");
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600003");

    Ok(())
}

#[laravel::test]
async fn each_company_and_code_counts_on_its_own(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    assert_eq!(next(&s.alpha, "QT").await?, "QT2600001");
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600002");
    assert_eq!(next(&s.beta, "QT").await?, "QT2600001");
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600001");
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600003");

    Ok(())
}

#[laravel::test]
async fn a_new_year_starts_again_in_the_companys_timezone(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600001");
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600002");

    // 20:00 UTC on 31 December is already 1 January 04:00 in Manila (the factory's timezone).
    app.travel_to(at("2026-12-31T20:00:00Z"));
    assert_eq!(next(&s.alpha, "QT").await?, "QT2700001");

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

    assert_eq!(next(&s.alpha, "QT").await?, "QT2600001");

    Ok(())
}

#[laravel::test]
async fn numbers_fetched_at_the_same_time_are_all_different(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    // Each task runs its own transaction. The test harness gives a test a single database
    // connection, so these run one after another here: this checks that every transaction
    // gets its own number, not that Postgres blocks a second caller. That needs two real
    // connections (see the Sprint 8 locking note in docs/decisions/framework-spikes.md).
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
    assert!(numbers.contains("QT2600001"));
    assert!(numbers.contains("QT2600050"));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Independent tests (tester, Sprint 3)
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn numbers_keep_counting_past_five_digits(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600001");

    db::query!("UPDATE document_sequences SET next_number = 99999")
        .update()
        .await?;

    assert_eq!(next(&s.alpha, "QT").await?, "QT2699999");
    assert_eq!(next(&s.alpha, "QT").await?, "QT26100000");
    assert_eq!(next(&s.alpha, "QT").await?, "QT26100001");

    Ok(())
}

#[laravel::test]
async fn the_year_is_the_companys_local_year_on_both_sides_of_utc(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let la = create!(Company::factory() { name: "West", code: "west", timezone: "America/Los_Angeles" }).await?;

    // 05:00 UTC on 1 January 2027 is still 31 December 2026, 21:00, in Los Angeles,
    // but already 1 January 13:00 in Manila.
    app.travel_to(at("2027-01-01T05:00:00Z"));
    assert_eq!(next(&la, "QT").await?, "QT2600001");
    assert_eq!(next(&s.alpha, "QT").await?, "QT2700001");

    // 08:00 UTC is midnight in Los Angeles: the new year starts again from 1.
    app.travel_to(at("2027-01-01T08:00:00Z"));
    assert_eq!(next(&la, "QT").await?, "QT2700001");

    // Going back to last year's sequence (a late document) continues it, not 00001.
    app.travel_to(at("2027-01-01T07:59:59Z"));
    assert_eq!(next(&la, "QT").await?, "QT2600002");

    Ok(())
}

#[laravel::test]
async fn codes_are_independent_and_kept_as_given(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    assert_eq!(next(&s.alpha, "PO").await?, "PO2600001");
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600001");
    assert_eq!(next(&s.alpha, "RCPT").await?, "RCPT2600001");
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600002");
    assert_eq!(next(&s.beta, "PO").await?, "PO2600001");
    assert_eq!(next(&s.alpha, "RCPT").await?, "RCPT2600002");

    Ok(())
}

#[laravel::test]
async fn several_numbers_in_one_save_are_all_different(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    let numbers = db::transaction(async |_| {
        let a = numbering::next(&s.alpha, "QT").await?;
        let b = numbering::next(&s.alpha, "QT").await?;
        let c = numbering::next(&s.alpha, "QT").await?;
        Ok(vec![a, b, c])
    })
    .await?;
    assert_eq!(numbers, vec!["QT2600001", "QT2600002", "QT2600003"]);

    // A later failed save inside the same year gives back only its own number.
    let failed: laravel::Result<()> = db::transaction(async |_| {
        assert_eq!(numbering::next(&s.alpha, "QT").await?, "QT2600004");
        Err(laravel::abort(422))
    })
    .await;
    assert!(failed.is_err());
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600004");

    Ok(())
}

#[laravel::test]
async fn a_company_with_an_unknown_timezone_counts_in_utc(app: Application) -> laravel::Result<()> {
    let broken = create!(Company::factory() { name: "Broken", code: "broken", timezone: "Mars/Olympus" }).await?;

    // 20:00 UTC on 31 December would be 1 January in Manila; an invalid zone falls back to UTC
    // (like `export::timezone`), so the number still comes out.
    app.travel_to(at("2026-12-31T20:00:00Z"));
    assert_eq!(next(&broken, "QT").await?, "QT2600001");

    Ok(())
}

#[laravel::test]
async fn numbers_are_unique_without_a_surrounding_transaction(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    assert_eq!(numbering::next(&s.alpha, "QT").await?, "QT2600001");
    assert_eq!(numbering::next(&s.alpha, "QT").await?, "QT2600002");
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600003");

    Ok(())
}

#[laravel::test]
async fn a_code_must_be_a_registered_document_type(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    for code in ["", "qt", "QT-1", "Q T", "TOOLONGCODE", "QT'; --", "XYZ", "INV"] {
        assert!(numbering::next(&s.alpha, code).await.is_err(), "{code:?} was accepted");
    }
    assert_eq!(numbering::next(&s.alpha, "RCPT").await?, "RCPT2600001");

    Ok(())
}
