//! Sprint 13 slice 1 (automatic SKU sequences): the pattern check and its database checks, the
//! fill-in in the company's local date, `numbering::next_sku`/`peek_sku`, setting the next number,
//! the shared counter, and the company's history labels. The settings page and the product form
//! are tested in `company_settings` and `auto_skus`.

use std::collections::HashSet;

use crate::support::{entries, product, two_companies};
use app::audit::{self, FieldChange};
use app::models::{Company, Product};
use app::numbering::{self, HighestSku};
use laravel::db;
use laravel::model::{create, update};
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, civil};
use laravel::validation::InvalidInput;

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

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

/// Sets the company's SKU prefix and digits, as Settings → Company saves them.
async fn use_prefix(company: &Company, prefix: &str, padding: i16) -> laravel::Result<Company> {
    let mut company = company.clone();
    audit::transaction(async || {
        update!(company {
            sku_prefix: prefix,
            sku_padding: padding,
        })
        .await
    })
    .await?;
    Ok(company)
}

/// Takes a SKU in its own transaction, as a product save does.
async fn next(company: &Company) -> laravel::Result<String> {
    audit::transaction(async || numbering::next_sku(company).await).await
}

async fn set_next(company: &Company, number: i64) -> laravel::Result<()> {
    audit::transaction(async || numbering::set_next_sku_number(company, number).await).await
}

// ---------------------------------------------------------------------------------------------
// Handing out SKUs
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn skus_count_up_from_one(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;

    assert_eq!(numbering::peek_sku(&alpha).await?, "ALPHA-2026-00001");
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00001");
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00002");
    assert_eq!(numbering::peek_sku(&alpha).await?, "ALPHA-2026-00003");
    assert_eq!(numbering::peek_sku_number(&alpha).await?, 3);
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00003", "peeking takes nothing");

    Ok(())
}

#[laravel::test]
async fn the_year_rolls_over_in_the_companys_timezone(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00001");
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00002");

    // 20:00 UTC on 31 December is already 1 January 04:00 in Manila (the factory's timezone).
    app.travel_to(at("2026-12-31T20:00:00Z"));
    assert_eq!(next(&alpha).await?, "ALPHA-2027-00001");
    assert_eq!(next(&alpha).await?, "ALPHA-2027-00002");

    Ok(())
}

#[laravel::test]
async fn a_prefix_without_a_date_keeps_counting_across_the_year(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-", 5).await?;
    assert_eq!(next(&alpha).await?, "ALPHA-00001");

    app.travel_to(at("2026-12-31T20:00:00Z"));
    assert_eq!(next(&alpha).await?, "ALPHA-00002");

    Ok(())
}

#[laravel::test]
async fn yy_and_month_fill_in_two_digits(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-03-10T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "A{yy}{month}-", 5).await?;
    assert_eq!(next(&alpha).await?, "A2603-00001");

    // The month restarts the count.
    app.travel_to(at("2026-04-10T00:00:00Z"));
    assert_eq!(next(&alpha).await?, "A2604-00001");

    Ok(())
}

#[test]
fn placeholders_fill_in_from_the_date() {
    let date = civil::date(2026, 3, 5);
    assert_eq!(numbering::fill_prefix("ALPHA-{year}-", date), "ALPHA-2026-");
    assert_eq!(numbering::fill_prefix("X{yy}/{month}.", date), "X26/03.");
    assert_eq!(numbering::fill_prefix("{year}{yy}{month}_", date), "20262603_");
    assert_eq!(numbering::fill_prefix("{yy}-", civil::date(2005, 11, 1)), "05-");
    assert_eq!(numbering::fill_prefix("PLAIN-", date), "PLAIN-");
}

#[test]
fn numbers_are_padded_and_outgrow_the_padding() {
    assert_eq!(numbering::format_number("ALPHA-2026-", 1, 3), "ALPHA-2026-001");
    assert_eq!(numbering::format_number("ALPHA-2026-", 999, 3), "ALPHA-2026-999");
    assert_eq!(numbering::format_number("ALPHA-2026-", 1000, 3), "ALPHA-2026-1000");
    assert_eq!(numbering::format_number("ALPHA-2026-", 42, 5), "ALPHA-2026-00042");
    assert_eq!(numbering::format_number("X", 7, 1), "X7");
    assert_eq!(numbering::format_number("X", 7, 10), "X0000000007");
}

#[laravel::test]
async fn three_digits_give_the_1000th_with_four(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 3).await?;
    assert_eq!(next(&alpha).await?, "ALPHA-2026-001");

    set_next(&alpha, 999).await?;
    assert_eq!(next(&alpha).await?, "ALPHA-2026-999");
    assert_eq!(next(&alpha).await?, "ALPHA-2026-1000");

    Ok(())
}

#[laravel::test]
async fn a_hand_typed_sku_of_the_same_form_is_jumped(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00001");

    product(&s.alpha, "Typed", "alpha-2026-00010").await?;
    // Not of the form prefix + digits: ignored.
    product(&s.alpha, "Suffix", "ALPHA-2026-00500X").await?;
    product(&s.alpha, "Other", "ALPHA-2025-00900").await?;

    assert_eq!(numbering::peek_sku(&alpha).await?, "ALPHA-2026-00011");
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00011");
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00012");

    Ok(())
}

#[laravel::test]
async fn an_archived_product_still_counts(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-", 5).await?;
    create!(Product::factory() { name: "Old", sku: "ALPHA-00041", owner_company: &s.alpha, active: false }).await?;

    assert_eq!(next(&alpha).await?, "ALPHA-00042");

    Ok(())
}

#[laravel::test]
async fn a_huge_typed_number_does_not_break_the_count(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-", 5).await?;
    // 30 digits would overflow a bigint: not counted.
    product(&s.alpha, "Huge", "ALPHA-123456789012345678901234567890").await?;

    assert_eq!(next(&alpha).await?, "ALPHA-00001");

    Ok(())
}

#[laravel::test]
async fn the_same_pattern_in_two_companies_shares_the_counter(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;
    let beta = use_prefix(&s.beta, "ALPHA-{year}-", 3).await?;

    assert_eq!(next(&alpha).await?, "ALPHA-2026-00001");
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00002");
    assert_eq!(
        next(&beta).await?,
        "ALPHA-2026-003",
        "Beta continues Alpha's counter in its own digits"
    );
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00004");

    let sharing = numbering::companies_sharing_sku_prefix(&alpha).await?;
    assert_eq!(sharing.iter().map(|c| c.id).collect::<Vec<_>>(), vec![beta.id]);

    Ok(())
}

#[laravel::test]
async fn only_companies_with_the_same_prefix_today_share(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;
    let beta = use_prefix(&s.beta, "BETA-{year}-", 5).await?;
    assert!(numbering::companies_sharing_sku_prefix(&alpha).await?.is_empty());

    // The same filled-in prefix from another pattern counts.
    let beta = use_prefix(&beta, "ALPHA-2026-", 5).await?;
    let sharing = numbering::companies_sharing_sku_prefix(&alpha).await?;
    assert_eq!(sharing.iter().map(|c| c.id).collect::<Vec<_>>(), vec![beta.id]);

    // Not next year: ALPHA-2027- against ALPHA-2026-.
    app.travel_to(at("2027-06-01T00:00:00Z"));
    assert!(numbering::companies_sharing_sku_prefix(&alpha).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_failed_save_gives_its_number_back(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00001");

    let failed: laravel::Result<()> = audit::transaction(async || {
        assert_eq!(numbering::next_sku(&alpha).await?, "ALPHA-2026-00002");
        Err(laravel::abort(422))
    })
    .await;
    assert!(failed.is_err());

    assert_eq!(next(&alpha).await?, "ALPHA-2026-00002");

    Ok(())
}

#[laravel::test]
async fn skus_taken_at_the_same_time_are_all_different(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;

    // One test connection: this checks every transaction gets its own number, not the waiting
    // (see the note in `numbering::numbers_fetched_at_the_same_time_are_all_different`).
    let handles: Vec<_> = (0..20)
        .map(|_| {
            let company = alpha.clone();
            task::spawn(async move { next(&company).await })
        })
        .collect();
    let mut skus = HashSet::new();
    for handle in handles {
        skus.insert(handle.await??);
    }

    assert_eq!(skus.len(), 20);
    assert!(skus.contains("ALPHA-2026-00020"));

    Ok(())
}

#[laravel::test]
async fn every_company_starts_on_one_shared_p_series(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    for company in [&s.alpha, &s.beta] {
        assert_eq!(company.sku_prefix, "P{yy}");
        assert_eq!(company.sku_padding, 5);
    }
    let stored = Company::query()
        .filter(Company::id.eq(s.beta.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(stored.sku_prefix, "P{yy}", "stored, not only in memory");

    // A product in each company takes the next number of the one series.
    assert_eq!(next(&s.alpha).await?, "P2600001");
    assert_eq!(next(&s.beta).await?, "P2600002");
    assert_eq!(next(&s.alpha).await?, "P2600003");
    assert_eq!(numbering::companies_sharing_sku_prefix(&s.alpha).await?.len(), 1);

    // After the new year in Manila (already 1 January at 20:00 UTC), the series starts again.
    app.travel_to(at("2026-12-31T20:00:00Z"));
    assert_eq!(next(&s.beta).await?, "P2700001");
    assert_eq!(next(&s.alpha).await?, "P2700002");

    // A prefix given at creation is kept.
    let given = create!(Company::factory() { code: "given", sku_prefix: "GIV/" }).await?;
    assert_eq!(given.sku_prefix, "GIV/");

    Ok(())
}

/// The migration writes the default out (it must never change); the constant names it.
#[laravel::test]
async fn the_column_default_is_the_default_constant(_app: Application) -> laravel::Result<()> {
    assert_eq!(numbering::DEFAULT_SKU_PREFIX, "P{yy}");
    assert_eq!(numbering::DEFAULT_SKU_PADDING, 5);
    let defaults = db::query!(
        "SELECT column_default FROM information_schema.columns \
         WHERE table_name = 'companies' AND column_name IN ('sku_prefix', 'sku_padding') \
         ORDER BY column_name"
    )
    .select_as::<String>()
    .await?;
    assert_eq!(defaults.len(), 2);
    assert_eq!(defaults[0], "5");
    assert!(
        defaults[1].starts_with(&format!("'{}'", numbering::DEFAULT_SKU_PREFIX)),
        "{defaults:?}"
    );

    Ok(())
}

#[laravel::test]
async fn a_generated_sku_taken_by_a_typed_one_says_save_again(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;
    let sku = next(&alpha).await?;
    product(&s.alpha, "Typed first", "alpha-2026-00001").await?;

    // The generated SKU's save hits the unique index, as if the typed one won the race.
    let saved = audit::transaction(async || {
        create!(Product::factory() { name: "Generated", sku: sku.as_str(), owner_company: &s.alpha }).await
    })
    .await;
    let (field, message) = refusal(numbering::explain_taken_sku(saved, &sku).await);
    assert_eq!(field, "sku");
    assert_eq!(
        message,
        "ALPHA-2026-00001 was just taken by another product. Save again."
    );

    // Other errors pass through untouched.
    let other: laravel::Result<()> = Err(laravel::abort(500));
    let passed = numbering::explain_taken_sku(other, &sku).await;
    assert!(passed.unwrap_err().downcast_ref::<InvalidInput>().is_none());

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Setting the next number
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn setting_the_next_number_moves_the_count(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00001");

    set_next(&alpha, 500).await?;
    assert_eq!(numbering::peek_sku(&alpha).await?, "ALPHA-2026-00500");
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00500");

    // Down again, above every existing SKU: allowed.
    set_next(&alpha, 50).await?;
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00050");

    Ok(())
}

#[laravel::test]
async fn the_next_number_must_be_above_an_existing_sku(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;
    product(&s.alpha, "Existing", "ALPHA-2026-00120").await?;
    assert_eq!(
        numbering::highest_sku(&alpha).await?,
        Some(HighestSku {
            sku: "ALPHA-2026-00120".to_owned(),
            number: 120
        })
    );

    let (field, message) = refusal(set_next(&alpha, 120).await);
    assert_eq!(field, "next_sku_number");
    assert_eq!(message, "ALPHA-2026-00120 already exists. Pick 121 or more.");
    assert_eq!(
        refusal(set_next(&alpha, 3).await).1,
        "ALPHA-2026-00120 already exists. Pick 121 or more."
    );

    set_next(&alpha, 121).await?;
    assert_eq!(next(&alpha).await?, "ALPHA-2026-00121");

    Ok(())
}

#[laravel::test]
async fn the_next_number_stays_between_1_and_999_999_999(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;

    for number in [0, -1, 1_000_000_000] {
        let (field, message) = refusal(set_next(&alpha, number).await);
        assert_eq!(field, "next_sku_number");
        assert_eq!(message, "Pick a number from 1 to 999,999,999.");
    }
    set_next(&alpha, 999_999_999).await?;
    assert_eq!(next(&alpha).await?, "ALPHA-2026-999999999");

    Ok(())
}

#[laravel::test]
async fn a_changed_next_number_is_one_line_of_the_settings_entry(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let before = entries("company", s.alpha.id).await?.len();
    let beta_before = entries("company", s.beta.id).await?.len();
    let mut alpha = s.alpha.clone();

    // One save: the pattern, digits and next number.
    audit::transaction(async || {
        update!(alpha {
            sku_prefix: "ALPHA-{yy}-",
            sku_padding: 6_i16,
        })
        .await?;
        numbering::set_next_sku_number(&alpha, 500).await
    })
    .await?;

    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 1, "one save, one entry");
    let log = logs.last().unwrap();
    assert_eq!(log.event, "updated");
    assert_eq!(log.company_id, Some(s.alpha.id), "in Alpha's Audit log");
    assert_eq!(
        log.changes.0,
        vec![
            change("SKU prefix", Some("P{yy}"), Some("ALPHA-{yy}-")),
            change("SKU digits", Some("5"), Some("6")),
            change("Next SKU number", Some("1"), Some("500")),
        ]
    );
    assert_eq!(
        entries("company", s.beta.id).await?.len(),
        beta_before,
        "nothing on Beta"
    );

    // The same number again changes nothing.
    audit::transaction(async || numbering::set_next_sku_number(&alpha, 500).await).await?;
    assert_eq!(entries("company", s.alpha.id).await?.len(), before + 1);

    Ok(())
}

#[laravel::test]
async fn a_new_company_leaves_its_sku_defaults_out_of_history(_app: Application) -> laravel::Result<()> {
    let company =
        audit::transaction(async || create!(Company::factory() { name: "Gamma", code: "gamma" }).await).await?;
    assert_eq!(company.sku_padding, 5);
    assert_eq!(company.sku_prefix, "P{yy}");

    let log = entries("company", company.id).await?.pop().expect("created entry");
    let fields: Vec<&str> = log.changes.0.iter().map(|c| c.field.as_str()).collect();
    assert!(!fields.contains(&"SKU prefix"), "{fields:?}");
    assert!(!fields.contains(&"SKU digits"), "{fields:?}");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The pattern check and the database checks
// ---------------------------------------------------------------------------------------------

#[test]
fn good_patterns_pass() {
    for pattern in [
        "ALPHA-{year}-",
        "ALPHA-",
        "A",
        "{year}-",
        "X{yy}{month}/",
        "SKU.",
        "A_B_",
        "ABCDEFGHIJKLMNOPQRST",
        "2026A",
        "P{year}",
        "ALP{yy}",
        "ALP{year}",
        "X-{year}{month}",
    ] {
        assert_eq!(numbering::check_prefix_pattern(pattern), None, "{pattern}");
    }
}

#[test]
fn bad_patterns_are_refused() {
    let characters = Some("Use capital letters, digits, - / . _ and {year}, {yy}, {month}.");
    let ending = Some("End the prefix with a capital letter, one of - / . _ or {year}, {yy}, {month}, not a digit.");

    assert_eq!(numbering::check_prefix_pattern("alpha-"), characters);
    assert_eq!(numbering::check_prefix_pattern("{date}-"), characters);
    assert_eq!(numbering::check_prefix_pattern("A B-"), characters);
    assert_eq!(numbering::check_prefix_pattern("ÄB-"), characters);
    assert_eq!(numbering::check_prefix_pattern("{YEAR}-"), characters);
    assert_eq!(numbering::check_prefix_pattern("ALP1"), ending);
    assert_eq!(numbering::check_prefix_pattern("{year}2"), ending);
    assert_eq!(numbering::check_prefix_pattern("2026"), ending);
    assert_eq!(numbering::check_prefix_pattern("P{year}1"), ending);
    let month = Some("Use {month} together with {year} or {yy}.");
    assert_eq!(numbering::check_prefix_pattern("M{month}-"), month);
    assert_eq!(numbering::check_prefix_pattern("{month}"), month);
    assert_eq!(numbering::check_prefix_pattern("P{yy}{month}"), None);
    assert_eq!(numbering::check_prefix_pattern("{month}/{year}/"), None);
    assert_eq!(
        numbering::check_prefix_pattern("ABCDEFGHIJKLMNOPQRSTU"),
        Some("Use at most 20 characters.")
    );
    assert_eq!(numbering::check_prefix_pattern(""), Some("Enter a prefix."));
}

#[laravel::test]
async fn the_database_refuses_what_the_check_refuses(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    for prefix in [
        "alpha-",
        "ALP1",
        "{year}2",
        "P{year}1",
        "{date}-",
        "",
        "M{month}-",
        "{month}",
    ] {
        let saved = use_prefix(&s.alpha, prefix, 5).await;
        assert!(saved.is_err_and(|error| db::is_check_violation(&error)), "{prefix:?}");
    }
    // 21 characters don't fit the column.
    assert!(use_prefix(&s.alpha, "ABCDEFGHIJKLMNOPQRSTU", 5).await.is_err());

    for padding in [0, 11] {
        let saved = use_prefix(&s.alpha, "ALPHA-", padding).await;
        assert!(saved.is_err_and(|error| db::is_check_violation(&error)), "{padding}");
    }

    // No prefix at all: the column is NOT NULL.
    let cleared = db::query!("UPDATE companies SET sku_prefix = NULL WHERE code = 'alpha'")
        .update()
        .await;
    assert!(cleared.is_err());
    use_prefix(&s.alpha, "A{yy}{month}/_.", 10).await?;
    use_prefix(&s.alpha, "ALP{yy}", 5).await?;
    use_prefix(&s.alpha, "P{yy}{month}", 5).await?;
    use_prefix(&s.alpha, "{month}/{year}/", 5).await?;
    use_prefix(&s.alpha, "P{year}{month}", 5).await?;
    use_prefix(&s.alpha, "ALPHA-{year}-", 1).await?;

    Ok(())
}

#[laravel::test]
async fn the_counter_is_stored_lowercase(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ALPHA-{year}-", 5).await?;
    next(&alpha).await?;

    let prefixes = db::query!("SELECT prefix FROM sku_sequences")
        .select_as::<String>()
        .await?;
    assert_eq!(prefixes, vec!["alpha-2026-".to_owned()]);

    let upper = db::query!("INSERT INTO sku_sequences (prefix, next_number) VALUES ('BETA-', 1)")
        .statement()
        .await;
    assert!(upper.is_err_and(|error| db::is_check_violation(&error)));

    Ok(())
}

#[laravel::test]
async fn an_invalid_timezone_falls_back_to_utc(app: Application) -> laravel::Result<()> {
    let company = create!(Company::factory() { name: "Zoneless", code: "zoneless", timezone: "Not/A_Zone" }).await?;
    let company = use_prefix(&company, "Z-{year}-", 5).await?;
    // Already 2027 in Manila, still 2026 in UTC.
    app.travel_to(at("2026-12-31T20:00:00Z"));

    assert_eq!(next(&company).await?, "Z-2026-00001");

    Ok(())
}

#[laravel::test]
async fn a_prefix_ending_in_date_digits_jumps_only_its_own_form(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "P{year}", 5).await?;
    assert_eq!(next(&alpha).await?, "P202600001");

    // Exactly `p2026` followed by only digits counts, whatever the case.
    product(&s.alpha, "Typed", "p202600010").await?;
    // The default `P{yy}` series (P26...) is another prefix: not counted here.
    product(&s.alpha, "Default series", "P2699999").await?;
    product(&s.alpha, "Letters after", "P2026000X9").await?;
    product(&s.alpha, "Other year", "P202799999").await?;
    product(&s.alpha, "Dash", "P2026-00500").await?;
    assert_eq!(
        numbering::highest_sku(&alpha).await?,
        Some(HighestSku {
            sku: "p202600010".to_owned(),
            number: 10
        })
    );

    assert_eq!(next(&alpha).await?, "P202600011");

    Ok(())
}

#[laravel::test]
async fn longer_digit_runs_are_other_series_and_never_move_the_count(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    // Another company's `P{yy}{month}` series, a pasted barcode, and a huge number.
    product(&s.beta, "Monthly", "P260600001").await?;
    product(&s.alpha, "Barcode", "P264800012345678").await?;
    product(&s.alpha, "Huge", "P26999999999999999999").await?;
    // Within the series' 5 digits: counts.
    product(&s.alpha, "Typed", "P2600010").await?;

    assert_eq!(numbering::highest_sku(&s.alpha).await?.map(|h| h.number), Some(10));
    assert_eq!(next(&s.alpha).await?, "P2600011");
    set_next(&s.alpha, 999_999_999).await?;

    Ok(())
}

#[laravel::test]
async fn the_series_grows_with_its_counter(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "X-", 3).await?;
    set_next(&alpha, 999).await?;
    assert_eq!(next(&alpha).await?, "X-999");
    assert_eq!(next(&alpha).await?, "X-1000");

    // The counter has 4 digits now, so a typed 4-digit SKU counts; 5 digits don't.
    product(&s.alpha, "Four", "X-5000").await?;
    product(&s.alpha, "Five", "X-60000").await?;
    assert_eq!(next(&alpha).await?, "X-5001");

    Ok(())
}

#[laravel::test]
async fn ten_digit_padding_still_sees_its_own_skus(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "T-", 10).await?;
    assert_eq!(next(&alpha).await?, "T-0000000001");
    product(&s.alpha, "Typed", "T-0000000050").await?;

    assert_eq!(next(&alpha).await?, "T-0000000051");
    let (_, message) = refusal(set_next(&alpha, 20).await);
    assert_eq!(message, "T-0000000050 already exists. Pick 51 or more.");

    Ok(())
}

#[laravel::test]
async fn a_new_company_with_other_sku_settings_lists_them(_app: Application) -> laravel::Result<()> {
    let company = audit::transaction(async || {
        create!(Company::factory() { name: "Delta", code: "delta", sku_prefix: "D-", sku_padding: 3_i16 }).await
    })
    .await?;

    let log = entries("company", company.id).await?.pop().expect("created entry");
    assert!(log.changes.0.contains(&change("SKU prefix", None, Some("D-"))));
    assert!(log.changes.0.contains(&change("SKU digits", None, Some("3"))));

    Ok(())
}

#[laravel::test]
async fn the_counter_never_goes_below_one(_app: Application) -> laravel::Result<()> {
    let zero = db::query!("INSERT INTO sku_sequences (prefix, next_number) VALUES ('z-', 0)")
        .statement()
        .await;
    assert!(zero.is_err_and(|error| db::is_check_violation(&error)));

    Ok(())
}
