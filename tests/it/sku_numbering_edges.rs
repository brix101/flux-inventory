//! Sprint 13 slice 1, the tester's edge cases for automatic SKU sequences: rollovers around
//! Manila midnight, the app's pattern check against the database's, odd SKUs next to the series,
//! the number cap, setting the next number and its history, sharing across timezones, and
//! `explain_taken_sku` on a clash that isn't the SKU's.

use crate::support::{entries, manager_of, product, two_companies};
use app::audit;
use app::models::{AuditLog, Company, Product, User};
use app::numbering::{self, HighestSku};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, civil};
use laravel::validation::InvalidInput;
use serde_json::Value;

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

async fn use_timezone(company: &Company, timezone: &str) -> laravel::Result<Company> {
    let mut company = company.clone();
    audit::transaction(async || update!(company { timezone: timezone }).await).await?;
    Ok(company)
}

async fn next(company: &Company) -> laravel::Result<String> {
    audit::transaction(async || numbering::next_sku(company).await).await
}

async fn set_next(company: &Company, number: i64) -> laravel::Result<()> {
    audit::transaction(async || numbering::set_next_sku_number(company, number).await).await
}

async fn stored(company: &Company) -> laravel::Result<Company> {
    Ok(Company::query()
        .filter(Company::id.eq(company.id))
        .first()
        .await?
        .expect("the company"))
}

/// The ids of the rows on a company's Audit log page.
async fn audit_ids(app: &Application, user: &User, code: &str) -> Vec<i64> {
    let page = app
        .get(format!("/{code}/settings/audit"))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia();
    page.prop("entries.data")
        .and_then(Value::as_array)
        .expect("entries")
        .iter()
        .filter_map(|row| row["id"].as_i64())
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Rollovers in the company's local date
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_default_series_turns_over_exactly_at_manila_midnight(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    // Manila is UTC+8: 1 January starts at 16:00 UTC on 31 December.
    app.travel_to(at("2026-12-31T15:59:59Z"));
    assert_eq!(numbering::sku_prefix_today(&s.alpha), "P26");
    assert_eq!(next(&s.alpha).await?, "P2600001");

    app.travel_to(at("2026-12-31T16:00:00Z"));
    assert_eq!(numbering::sku_prefix_today(&s.alpha), "P27");
    assert_eq!(numbering::peek_sku(&s.alpha).await?, "P2700001");
    assert_eq!(next(&s.beta).await?, "P2700001");

    // The old year's counter is kept, not reused for the new one.
    app.travel_to(at("2026-12-31T15:00:00Z"));
    assert_eq!(next(&s.alpha).await?, "P2600002");

    Ok(())
}

#[laravel::test]
async fn the_month_turns_over_at_manila_midnight_padded_to_two_digits(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let alpha = use_prefix(&s.alpha, "M{yy}{month}-", 3).await?;

    app.travel_to(at("2026-09-30T15:59:59Z"));
    assert_eq!(next(&alpha).await?, "M2609-001");
    app.travel_to(at("2026-09-30T16:00:00Z"));
    assert_eq!(next(&alpha).await?, "M2610-001");
    app.travel_to(at("2026-12-31T16:00:00Z"));
    assert_eq!(next(&alpha).await?, "M2701-001");

    Ok(())
}

/// `{month}` without a year would fill in the same text every January and continue last year's
/// count, so it is refused (decided in fix round 1), by the app and the database.
#[laravel::test]
async fn a_month_without_a_year_is_refused(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    assert_eq!(
        numbering::check_prefix_pattern("M{month}-"),
        Some("Use {month} together with {year} or {yy}.")
    );
    let saved = use_prefix(&s.alpha, "M{month}-", 5).await;
    assert!(saved.is_err_and(|e| db::is_check_violation(&e)));

    Ok(())
}

#[test]
fn two_digit_years_and_months_keep_their_leading_zero() {
    assert_eq!(numbering::fill_prefix("{yy}", civil::date(2100, 1, 1)), "00");
    assert_eq!(numbering::fill_prefix("{yy}", civil::date(2009, 12, 31)), "09");
    assert_eq!(numbering::fill_prefix("{month}", civil::date(2026, 1, 1)), "01");
    assert_eq!(numbering::fill_prefix("{month}", civil::date(2026, 12, 1)), "12");
    assert_eq!(
        numbering::fill_prefix("{year}{yy}{month}{year}", civil::date(2026, 7, 4)),
        "202626072026"
    );
}

#[laravel::test]
async fn an_empty_or_unknown_timezone_fills_in_the_utc_date(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-12-31T20:00:00Z"));

    for timezone in ["", "Mars/Olympus", "UTC+8"] {
        let alpha = use_timezone(&s.alpha, timezone).await?;
        assert_eq!(numbering::sku_prefix_today(&alpha), "P26", "{timezone:?}");
    }
    let alpha = use_timezone(&s.alpha, "").await?;
    assert_eq!(next(&alpha).await?, "P2600001");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Patterns: the app's check and the database's agree
// ---------------------------------------------------------------------------------------------

const PATTERNS: [&str; 50] = [
    // Allowed.
    "ABCDEFGHIJKLMNOPQRST",
    "ABCDEFGHIJKLMN{year}",
    "{month}{month}{yy}",
    "{yy}{yy}",
    "-",
    "_",
    ".",
    "/",
    "{yy}",
    "0A",
    "A0B",
    "P{yy}{month}",
    "9-",
    "{year}/{month}/",
    // Refused.
    "ABCDEFGHIJKLMNO{year}",
    "ABCDEFGHIJKLMNOPQRSTU",
    "",
    "p{yy}",
    "P{YY}",
    "P{Year}",
    "{YEAR}",
    "{yy",
    "yy}",
    "P{yy",
    "P{yy}}",
    "{{yy}}",
    "{ yy}",
    "P {yy}",
    " P",
    "P ",
    "P\t",
    "P\n",
    "PÉ",
    "Ｐ",
    "P٣A",
    "P{yy}1",
    "P0",
    "P{day}",
    "P{y}",
    "P{}",
    "{}",
    "P+",
    "P#",
    "P%",
    "P*",
    "P\\",
    "P'",
    "P\"",
    "P$",
    "P{year}{month}0",
];

#[test]
fn the_pattern_check_on_the_edges() {
    let allowed: Vec<&str> = PATTERNS
        .iter()
        .copied()
        .filter(|p| numbering::check_prefix_pattern(p).is_none())
        .collect();
    assert_eq!(allowed, PATTERNS[..14].to_vec());
    assert_eq!(
        numbering::check_prefix_pattern("ABCDEFGHIJKLMNO{year}"),
        Some("Use at most 20 characters.")
    );
    assert_eq!(
        numbering::check_prefix_pattern("P\0"),
        numbering::check_prefix_pattern("P#")
    );
}

#[laravel::test]
async fn the_database_accepts_exactly_what_the_app_accepts(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let id = s.alpha.id;

    for pattern in PATTERNS {
        let written = db::query!("UPDATE companies SET sku_prefix = {pattern} WHERE id = {id}")
            .update()
            .await;
        assert_eq!(
            written.is_ok(),
            numbering::check_prefix_pattern(pattern).is_none(),
            "{pattern:?}: database {written:?}"
        );
    }

    for padding in [-1_i16, 0, 11, i16::MAX] {
        let written = db::query!("UPDATE companies SET sku_padding = {padding} WHERE id = {id}")
            .update()
            .await;
        assert!(written.is_err_and(|e| db::is_check_violation(&e)), "{padding}");
    }
    for padding in [1_i16, 10] {
        db::query!("UPDATE companies SET sku_padding = {padding} WHERE id = {id}")
            .update()
            .await?;
    }

    for prefix in ["P26", "Alpha-", "é"] {
        let written = db::query!("INSERT INTO sku_sequences (prefix, next_number) VALUES ({prefix}, 1)")
            .statement()
            .await;
        assert_eq!(written.is_ok(), prefix == "é", "{prefix:?}: lowercase only");
    }
    db::query!("INSERT INTO sku_sequences (prefix, next_number) VALUES ('p26', 1)")
        .statement()
        .await?;
    let twice = db::query!("INSERT INTO sku_sequences (prefix, next_number) VALUES ('p26', 5)")
        .statement()
        .await;
    assert!(
        twice.is_err_and(|e| db::is_unique_violation(&e)),
        "one counter per prefix"
    );

    Ok(())
}

#[laravel::test]
async fn a_twenty_character_pattern_with_placeholders_works(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "ABCDEFGHIJKLMN{year}", 10).await?;

    assert_eq!(next(&alpha).await?, "ABCDEFGHIJKLMN20260000000001");
    assert_eq!(stored(&alpha).await?.sku_prefix, "ABCDEFGHIJKLMN{year}");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Padding and the cap
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn one_digit_grows_past_nine_and_ten_digits_pad_fully(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "X-", 1).await?;
    assert_eq!(next(&alpha).await?, "X-1");
    set_next(&alpha, 9).await?;
    assert_eq!(next(&alpha).await?, "X-9");
    assert_eq!(next(&alpha).await?, "X-10");

    let alpha = use_prefix(&alpha, "X-", 10).await?;
    assert_eq!(next(&alpha).await?, "X-0000000011");
    set_next(&alpha, 999_999_999).await?;
    assert_eq!(next(&alpha).await?, "X-0999999999");
    assert_eq!(
        next(&alpha).await?,
        "X-1000000000",
        "the counter goes past the settable cap"
    );

    Ok(())
}

#[laravel::test]
async fn a_pasted_long_number_does_not_hijack_the_series(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    // A hand-edited SKU of the series' prefix with a long number (a pasted barcode).
    product(&s.alpha, "Pasted", "P264800012345678").await?;

    assert_eq!(next(&s.alpha).await?, "P2600001", "longer than the series: not counted");
    set_next(&s.alpha, 999_999_999).await?;
    assert_eq!(next(&s.alpha).await?, "P26999999999");

    Ok(())
}

#[laravel::test]
async fn the_refusal_never_suggests_a_number_above_the_cap(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    // A 9-digit series whose highest SKU is the cap itself.
    let alpha = use_prefix(&s.alpha, "P{yy}", 9).await?;
    product(&s.alpha, "At the cap", "P26999999999").await?;

    let (field, message) = refusal(set_next(&alpha, 999_999_999).await);
    assert_eq!(field, "next_sku_number");
    assert_eq!(
        message,
        "P26999999999 is past the maximum; rename that product's SKU first."
    );
    assert!(!message.contains("1000000000"), "{message}");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Which existing SKUs count
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn only_the_prefix_followed_by_ascii_digits_counts(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    for (name, sku) in [
        ("Bare", "P26"),
        ("Letters", "P26abc"),
        ("Space", "P26 1"),
        ("Dash", "P26-5"),
        ("Trailing space", "P2600900 "),
        ("Leading space", " P2600800"),
        ("Arabic digit", "P26٣٣٣"),
        ("Fullwidth digit", "P26９９９"),
        ("Plus", "P26+700"),
        ("Inside", "XP2600600"),
        ("Nineteen digits", "P261234567890123456789"),
        ("Lowercase", "p2600010"),
    ] {
        product(&s.alpha, name, sku).await?;
    }

    assert_eq!(
        numbering::highest_sku(&s.alpha).await?,
        Some(HighestSku {
            sku: "p2600010".to_owned(),
            number: 10
        })
    );
    assert_eq!(next(&s.alpha).await?, "P2600011");

    Ok(())
}

#[laravel::test]
async fn digits_beyond_the_series_length_do_not_count(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    product(&s.alpha, "Long", "P26999999999999999998").await?;
    product(&s.alpha, "Six digits", "P26000007").await?;

    assert_eq!(numbering::peek_sku_number(&s.alpha).await?, 1);
    assert_eq!(next(&s.alpha).await?, "P2600001");
    assert_eq!(next(&s.alpha).await?, "P2600002");

    Ok(())
}

#[laravel::test]
async fn dots_underscores_and_slashes_in_the_prefix_are_literal(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let alpha = use_prefix(&s.alpha, "A.B_C/", 5).await?;
    product(&s.alpha, "Dot as any", "AXB_C/00050").await?;
    product(&s.alpha, "Underscore as any", "A.BXC/00060").await?;
    product(&s.alpha, "Percent", "A.B%00070").await?;
    product(&s.alpha, "Real", "a.b_c/00007").await?;

    assert_eq!(numbering::highest_sku(&alpha).await?.map(|h| h.number), Some(7));
    assert_eq!(next(&alpha).await?, "A.B_C/00008");

    // `A_` isn't a wildcard for `AB`.
    let alpha = use_prefix(&alpha, "A_", 5).await?;
    product(&s.alpha, "AB", "AB00009").await?;
    assert_eq!(next(&alpha).await?, "A_00001");

    Ok(())
}

#[laravel::test]
async fn the_higher_of_counter_and_existing_wins_either_way(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    set_next(&s.alpha, 50).await?;
    product(&s.alpha, "Lower typed", "P2600010").await?;
    assert_eq!(next(&s.alpha).await?, "P2600050", "the counter is higher");

    product(&s.alpha, "Higher typed", "P2600100").await?;
    product(&s.alpha, "Archived higher", "P2600200").await?;
    let archived = Product::query()
        .filter(Product::sku.eq("P2600200"))
        .first()
        .await?
        .unwrap();
    let mut archived = archived;
    audit::transaction(async || update!(archived { active: false }).await).await?;
    assert_eq!(next(&s.alpha).await?, "P2600201", "an archived SKU still counts");
    assert_eq!(next(&s.alpha).await?, "P2600202", "and the counter moved past it");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Setting the next number: history and failures
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_failed_settings_save_changes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    product(&s.alpha, "Existing", "ALP-26-00120").await?;
    let before = entries("company", s.alpha.id).await?.len();
    let mut alpha = s.alpha.clone();

    // The next number is refused after the pattern changed in the same save.
    let refused = audit::transaction(async || {
        update!(alpha {
            sku_prefix: "ALP-{yy}-",
            sku_padding: 6_i16
        })
        .await?;
        numbering::set_next_sku_number(&alpha, 120).await
    })
    .await;
    assert_eq!(
        refusal(refused),
        (
            "next_sku_number".to_owned(),
            "ALP-26-00120 already exists. Pick 121 or more.".to_owned()
        )
    );

    // Another failure after a good number.
    let mut alpha = s.alpha.clone();
    let failed: laravel::Result<()> = audit::transaction(async || {
        update!(alpha {
            sku_prefix: "ALP-{yy}-"
        })
        .await?;
        numbering::set_next_sku_number(&alpha, 500).await?;
        Err(laravel::abort(500))
    })
    .await;
    assert!(failed.is_err());

    assert_eq!(entries("company", s.alpha.id).await?.len(), before, "no history");
    let kept = stored(&s.alpha).await?;
    assert_eq!((kept.sku_prefix.as_str(), kept.sku_padding), ("P{yy}", 5));
    let unchanged = use_prefix(&s.alpha, "ALP-{yy}-", 5).await?;
    assert_eq!(numbering::peek_sku(&unchanged).await?, "ALP-26-00121");

    Ok(())
}

#[laravel::test]
async fn the_next_number_alone_writes_one_entry_per_sharing_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@sku.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@sku.test").await?;
    let before = AuditLog::query().get().await?.len();

    set_next(&s.alpha, 500).await?;

    let logs = AuditLog::query().get().await?;
    assert_eq!(logs.len(), before + 2, "one entry on each company sharing P26");
    let lines = |log: &AuditLog| -> Vec<(String, Option<String>, Option<String>)> {
        log.changes
            .0
            .iter()
            .map(|c| (c.field.clone(), c.old.clone(), c.new.clone()))
            .collect()
    };
    let expected = vec![(
        "Next SKU number".to_owned(),
        Some("1".to_owned()),
        Some("500".to_owned()),
    )];

    let alpha_log = entries("company", s.alpha.id).await?.pop().unwrap();
    assert_eq!(alpha_log.event, "updated");
    assert_eq!(alpha_log.company_id, Some(s.alpha.id));
    assert!(alpha_log.owner_company_id.is_none_or(|owner| owner == s.alpha.id));
    assert_eq!(lines(&alpha_log), expected);

    // Beta shares the default series, so its next SKU moved too, and its history says so.
    assert_eq!(numbering::peek_sku(&s.beta).await?, "P2600500");
    let beta_log = entries("company", s.beta.id).await?.pop().unwrap();
    assert_eq!(beta_log.event, "updated");
    assert_eq!(beta_log.company_id, Some(s.beta.id));
    assert_eq!(lines(&beta_log), expected);

    // Each entry is in its own company's Audit log only.
    let alpha_page = audit_ids(&app, &ana, "alpha").await;
    let beta_page = audit_ids(&app, &ben, "beta").await;
    assert!(alpha_page.contains(&alpha_log.id) && !alpha_page.contains(&beta_log.id));
    assert!(beta_page.contains(&beta_log.id) && !beta_page.contains(&alpha_log.id));

    Ok(())
}

#[laravel::test]
async fn the_number_already_next_writes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let before = entries("company", s.alpha.id).await?.len();

    // No counter row yet: 1 is already next.
    set_next(&s.alpha, 1).await?;
    // The next number comes from an existing SKU, not the counter.
    product(&s.alpha, "Typed", "P2600009").await?;
    set_next(&s.alpha, 10).await?;
    // The same pattern and digits saved again.
    use_prefix(&s.alpha, "P{yy}", 5).await?;

    assert_eq!(entries("company", s.alpha.id).await?.len(), before);

    // The old value shown is the number that was next, from the existing SKU.
    set_next(&s.alpha, 40).await?;
    let log = entries("company", s.alpha.id).await?.pop().unwrap();
    assert_eq!(log.changes.0.len(), 1);
    assert_eq!(log.changes.0[0].old.as_deref(), Some("10"));
    assert_eq!(log.changes.0[0].new.as_deref(), Some("40"));

    Ok(())
}

#[laravel::test]
async fn an_edited_pattern_is_checked_against_its_own_prefix(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    product(&s.alpha, "Default series", "P2600300").await?;
    let mut editing = s.alpha.clone();
    editing.sku_prefix = "NEW-".to_owned();

    // Not saved yet: the check reads the edited pattern's prefix, where nothing exists.
    audit::transaction(async || numbering::set_next_sku_number(&editing, 5).await).await?;
    let editing = use_prefix(&s.alpha, "NEW-", 5).await?;
    assert_eq!(next(&editing).await?, "NEW-00005");
    assert_eq!(
        numbering::peek_sku(&s.alpha).await?,
        "P2600301",
        "the old series is untouched"
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Sharing a counter across timezones
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn companies_share_only_while_their_local_dates_agree(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let beta = use_timezone(&s.beta, "UTC").await?;

    app.travel_to(at("2026-12-31T10:00:00Z"));
    let sharing = numbering::companies_sharing_sku_prefix(&s.alpha).await?;
    assert_eq!(sharing.iter().map(|c| c.id).collect::<Vec<_>>(), vec![beta.id]);

    // 1 January in Manila, still 31 December in UTC.
    app.travel_to(at("2026-12-31T20:00:00Z"));
    assert!(numbering::companies_sharing_sku_prefix(&s.alpha).await?.is_empty());
    assert!(numbering::companies_sharing_sku_prefix(&beta).await?.is_empty());
    assert_eq!(next(&s.alpha).await?, "P2700001");
    assert_eq!(next(&beta).await?, "P2600001");
    assert_eq!(next(&s.alpha).await?, "P2700002");

    // Different patterns filling in the same prefix share, whatever the case typed.
    let gamma =
        create!(Company::factory() { name: "Gamma", code: "gamma", timezone: "UTC", sku_prefix: "P2026-" }).await?;
    let beta = use_prefix(&beta, "P{year}-", 5).await?;
    let sharing = numbering::companies_sharing_sku_prefix(&beta).await?;
    assert_eq!(sharing.iter().map(|c| c.id).collect::<Vec<_>>(), vec![gamma.id]);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// explain_taken_sku on other results
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_barcode_clash_is_not_reported_as_a_taken_sku(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    create!(Product::factory() { sku: "OTHER-1", barcode: Some("4801234567890"), owner_company: &s.alpha }).await?;

    let saved = audit::transaction(async || {
        let sku = numbering::next_sku(&s.alpha).await?;
        create!(Product::factory() { sku: sku.as_str(), barcode: Some("4801234567890"), owner_company: &s.alpha }).await
    })
    .await;
    let explained = numbering::explain_taken_sku(saved, "P2600001").await;
    let error = explained.expect_err("still refused");
    assert!(error.downcast_ref::<InvalidInput>().is_none(), "{error}");
    assert!(db::is_unique_violation(&error));

    // The number went back with the failed save.
    assert_eq!(next(&s.alpha).await?, "P2600001");

    // A good save passes through.
    assert_eq!(numbering::explain_taken_sku(Ok(7), "P2600002").await?, 7);

    Ok(())
}
