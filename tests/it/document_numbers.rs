//! Sprint 13 slice 4 (editable document number sequences), the engine: the `DOCUMENT_TYPES`
//! registry, each company's patterns in `document_number_formats`, the counter per company and
//! filled-in prefix, the forward-only next number, and the company's history lines. The
//! "Document numbers" card on Settings → Company is tested with the page. `numbering::next`'s
//! counting itself is in `numbering`.

use crate::support::{entries, two_companies};
use app::audit::{self, FieldChange};
use app::models::{Company, DocumentNumberFormat};
use app::numbering::{self, DocumentFormat, DocumentNumberChange};
use laravel::db::sqlx::AssertSqlSafe;
use laravel::db::{self, col};
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, civil};
use laravel::validation::InvalidInput;

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

/// Takes a number in its own transaction, as a document's save does.
async fn next(company: &Company, code: &str) -> laravel::Result<String> {
    audit::transaction(async || numbering::next(company, code).await).await
}

async fn save(company: &Company, changes: &[DocumentNumberChange]) -> laravel::Result<()> {
    audit::transaction(async || numbering::save_document_numbers(company, changes).await).await
}

fn pattern(code: &str, prefix: &str, padding: i16) -> DocumentNumberChange {
    DocumentNumberChange {
        code: code.to_owned(),
        prefix: Some(prefix.to_owned()),
        padding: Some(padding),
        next_number: None,
    }
}

fn pattern_and_next(code: &str, prefix: &str, padding: i16, number: i64) -> DocumentNumberChange {
    DocumentNumberChange {
        next_number: Some(number),
        ..pattern(code, prefix, padding)
    }
}

fn next_number(code: &str, number: i64) -> DocumentNumberChange {
    DocumentNumberChange {
        code: code.to_owned(),
        next_number: Some(number),
        ..DocumentNumberChange::default()
    }
}

/// The card's "Next: …" preview for one type.
async fn preview(company: &Company, code: &str) -> laravel::Result<String> {
    let rows = numbering::document_numberings(company).await?;
    Ok(rows
        .into_iter()
        .find(|row| row.code == code)
        .expect("a registered type")
        .next)
}

/// Every field error of a refused save, in order.
fn refusals<T: std::fmt::Debug>(result: laravel::Result<T>) -> Vec<(String, String)> {
    let error = result.expect_err("refused");
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("not a validation error: {error}"));
    invalid
        .errors()
        .iter()
        .flat_map(|(field, messages)| messages.iter().map(move |message| (field.clone(), message.clone())))
        .collect()
}

fn refusal<T: std::fmt::Debug>(result: laravel::Result<T>) -> (String, String) {
    refusals(result).into_iter().next().expect("an error")
}

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old: old.map(str::to_owned),
        new: new.map(str::to_owned),
    }
}

// ---------------------------------------------------------------------------------------------
// The registry and the defaults
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn every_planned_document_type_is_registered(_app: Application) -> laravel::Result<()> {
    let types: Vec<(&str, &str, &str)> = numbering::DOCUMENT_TYPES
        .iter()
        .map(|t| (t.code, t.label, t.default_prefix))
        .collect();
    assert_eq!(
        types,
        vec![
            ("PO", "Purchase orders", "PO{yy}"),
            ("REQ", "Requisitions", "REQ{yy}"),
            ("RCPT", "Receipts", "RCPT{yy}"),
            ("PAY", "Supplier payments", "PAY{yy}"),
            ("QT", "Quotations and sales orders", "QT{yy}"),
            ("IT", "Transfers between companies", "IT{yy}"),
            ("RCV", "Customer payments", "RCV{yy}"),
            ("MO", "Manufacturing orders", "MO{yy}"),
        ]
    );
    for t in numbering::DOCUMENT_TYPES {
        assert_eq!(numbering::check_prefix_pattern(t.default_prefix), None, "{}", t.code);
        assert_eq!(numbering::document_type(t.code).map(|found| found.code), Some(t.code));
    }
    assert!(numbering::document_type("XYZ").is_none());
    assert!(numbering::document_type("po").is_none(), "codes are exact");
    assert_eq!(numbering::DEFAULT_DOCUMENT_PADDING, 5);

    Ok(())
}

#[laravel::test]
async fn with_no_edits_every_type_uses_its_default(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    assert_eq!(next(&s.alpha, "PO").await?, "PO2600001");
    assert_eq!(next(&s.alpha, "REQ").await?, "REQ2600001");
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600002");
    for (code, expected) in [
        ("RCPT", "RCPT2600001"),
        ("PAY", "PAY2600001"),
        ("QT", "QT2600001"),
        ("IT", "IT2600001"),
        ("RCV", "RCV2600001"),
        ("MO", "MO2600001"),
    ] {
        assert_eq!(next(&s.alpha, code).await?, expected);
    }
    assert_eq!(
        numbering::document_format(&s.alpha, "PO").await?,
        DocumentFormat {
            prefix: "PO{yy}".into(),
            padding: 5
        }
    );
    assert_eq!(DocumentNumberFormat::query().count().await?, 0, "no rows until edited");

    Ok(())
}

#[laravel::test]
async fn an_unregistered_code_is_an_error(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    for code in ["XYZ", "po", "", "PO-1", "QT'; --"] {
        assert!(next(&s.alpha, code).await.is_err(), "{code:?} was accepted");
        assert!(
            numbering::peek_document_number(&s.alpha, code).await.is_err(),
            "{code:?} was peeked"
        );
    }
    let count = db::query!("SELECT count(*) FROM document_sequences")
        .scalar::<i64>()
        .await?;
    assert_eq!(count, Some(0), "nothing counted");

    let (field, message) = refusal(save(&s.alpha, &[next_number("XYZ", 5)]).await);
    assert_eq!(field, "document_numbers", "never a key from the client's code");
    assert_eq!(message, "Unknown document type.");

    let (field, message) = refusal(save(&s.alpha, &[next_number("PO", 5), next_number("PO", 9)]).await);
    assert_eq!(field, "document_numbers");
    assert_eq!(message, "Send each document type once.");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Patterns per company
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_custom_pattern_is_alphas_own(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    save(&s.alpha, &[pattern("PO", "PO/{yy}/", 4)]).await?;

    assert_eq!(preview(&s.alpha, "PO").await?, "PO/26/0001");
    assert_eq!(next(&s.alpha, "PO").await?, "PO/26/0001");
    assert_eq!(next(&s.alpha, "PO").await?, "PO/26/0002");
    assert_eq!(next(&s.beta, "PO").await?, "PO2600001", "Beta keeps the default");
    assert_eq!(next(&s.alpha, "REQ").await?, "REQ2600001", "other types keep theirs");

    let row = DocumentNumberFormat::query()
        .filter(DocumentNumberFormat::company_id.eq(s.alpha.id))
        .first()
        .await?
        .expect("a row once edited");
    assert_eq!(
        (row.code.as_str(), row.prefix.as_str(), row.padding),
        ("PO", "PO/{yy}/", 4)
    );
    assert_eq!(DocumentNumberFormat::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn numbers_are_counted_per_company_never_across(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    // The same pattern in both companies still counts on its own in each.
    save(&s.alpha, &[pattern("PO", "PUR-", 5)]).await?;
    save(&s.beta, &[pattern("PO", "PUR-", 5)]).await?;
    assert_eq!(next(&s.alpha, "PO").await?, "PUR-00001");
    assert_eq!(next(&s.alpha, "PO").await?, "PUR-00002");
    assert_eq!(next(&s.beta, "PO").await?, "PUR-00001");

    // Beta's next number and pattern never touch Alpha's.
    save(&s.beta, &[next_number("PO", 50)]).await?;
    save(&s.beta, &[pattern("REQ", "R-", 3)]).await?;
    assert_eq!(next(&s.alpha, "PO").await?, "PUR-00003");
    assert_eq!(next(&s.alpha, "REQ").await?, "REQ2600001");
    assert_eq!(numbering::peek_document_number(&s.beta, "PO").await?, 50);

    Ok(())
}

#[laravel::test]
async fn a_migrated_counter_row_continues(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    // What the migration makes of an old (company, "PO", 2026, next 7) row.
    let (company_id, now) = (s.alpha.id, laravel::now().timestamp());
    db::query!(
        "INSERT INTO document_sequences (company_id, prefix, next_number, created_at, updated_at) \
         VALUES ({company_id}, 'po26', 7, {now}, {now})"
    )
    .statement()
    .await?;

    assert_eq!(numbering::peek_document_number(&s.alpha, "PO").await?, 7);
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600007");
    assert_eq!(next(&s.beta, "PO").await?, "PO2600001");

    Ok(())
}

#[laravel::test]
async fn switching_back_to_the_default_continues_its_count(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600001");
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600002");

    save(&s.alpha, &[pattern("PO", "PO/{yy}/", 4)]).await?;
    assert_eq!(next(&s.alpha, "PO").await?, "PO/26/0001", "a new prefix starts at 1");

    save(&s.alpha, &[pattern("PO", "PO{yy}", 5)]).await?;
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600003");

    save(&s.alpha, &[pattern("PO", "PO/{yy}/", 4)]).await?;
    assert_eq!(next(&s.alpha, "PO").await?, "PO/26/0002");

    Ok(())
}

#[laravel::test]
async fn a_new_local_year_restarts_the_count(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-12-31T15:00:00Z"));
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600001", "23:00 in Manila");

    // 20:00 UTC on 31 December is 1 January 04:00 in Manila (the factory's timezone).
    app.travel_to(at("2026-12-31T20:00:00Z"));
    assert_eq!(next(&s.alpha, "PO").await?, "PO2700001");
    assert_eq!(preview(&s.alpha, "PO").await?, "PO2700002");

    // `{month}` restarts each month; a prefix without a date never restarts.
    save(
        &s.alpha,
        &[pattern("REQ", "REQ{yy}{month}-", 3), pattern("QT", "Q-", 5)],
    )
    .await?;
    assert_eq!(next(&s.alpha, "REQ").await?, "REQ2701-001");
    assert_eq!(next(&s.alpha, "QT").await?, "Q-00001");
    app.travel_to(at("2027-02-01T00:00:00Z"));
    assert_eq!(next(&s.alpha, "REQ").await?, "REQ2702-001");
    assert_eq!(next(&s.alpha, "QT").await?, "Q-00002");

    Ok(())
}

#[laravel::test]
async fn an_invalid_timezone_fills_in_the_utc_date(app: Application) -> laravel::Result<()> {
    let mut broken = two_companies().await?.alpha;
    update!(broken {
        timezone: "Mars/Olympus"
    })
    .await?;
    app.travel_to(at("2026-12-31T20:00:00Z"));

    assert_eq!(next(&broken, "PO").await?, "PO2600001");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The next number
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_next_number_can_move_forward(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    save(&s.alpha, &[next_number("PO", 100)]).await?;
    assert_eq!(preview(&s.alpha, "PO").await?, "PO2600100");
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600100");
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600101");

    // The same number as now changes nothing.
    save(&s.alpha, &[next_number("PO", 102)]).await?;
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600102");

    Ok(())
}

#[laravel::test]
async fn the_next_number_never_goes_back(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    for _ in 0..11 {
        next(&s.alpha, "PO").await?;
    }

    let (field, message) = refusal(save(&s.alpha, &[next_number("PO", 11)]).await);
    assert_eq!(field, "document_numbers.PO.next_number");
    assert_eq!(message, "PO2600011 may already be used. Pick 12 or more.");
    refusal(save(&s.alpha, &[next_number("PO", 1)]).await);
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600012");

    // The message uses the pattern being saved.
    let (_, message) = refusal(save(&s.alpha, &[pattern_and_next("PO", "PO{yy}", 4, 3)]).await);
    assert_eq!(message, "PO260012 may already be used. Pick 13 or more.");
    assert_eq!(
        numbering::document_format(&s.alpha, "PO").await?.padding,
        5,
        "nothing saved"
    );

    Ok(())
}

#[laravel::test]
async fn the_next_number_applies_to_the_new_prefix(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    for _ in 0..20 {
        next(&s.alpha, "PO").await?;
    }

    // The new prefix starts at 1, so 5 is forward for it.
    save(
        &s.alpha,
        &[DocumentNumberChange {
            code: "PO".into(),
            prefix: Some("PO/{yy}/".into()),
            padding: Some(4),
            next_number: Some(5),
        }],
    )
    .await?;
    assert_eq!(next(&s.alpha, "PO").await?, "PO/26/0005");

    Ok(())
}

#[laravel::test]
async fn the_next_number_is_capped(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    for number in [0, -1, 1_000_000_000] {
        let (field, message) = refusal(save(&s.alpha, &[next_number("PO", number)]).await);
        assert_eq!(field, "document_numbers.PO.next_number");
        assert_eq!(message, "Pick a number from 1 to 999,999,999.");
    }
    save(&s.alpha, &[next_number("PO", 999_999_999)]).await?;
    assert_eq!(next(&s.alpha, "PO").await?, "PO26999999999");
    assert_eq!(
        next(&s.alpha, "PO").await?,
        "PO261000000000",
        "documents keep counting past it"
    );

    // Past the cap, the refusal never asks for a number it would refuse.
    let (_, message) = refusal(save(&s.alpha, &[next_number("PO", 999_999_999)]).await);
    assert_eq!(
        message,
        "PO261000000000 may already be used, and the next number can't go past 999,999,999."
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn two_types_cant_fill_in_the_same_prefix(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    let (field, message) = refusal(save(&s.alpha, &[pattern("REQ", "PO{yy}", 5)]).await);
    assert_eq!(field, "document_numbers.REQ.prefix");
    assert_eq!(message, "Already used by Purchase orders.");

    // A different pattern filling in the same text is refused too, ignoring case.
    save(&s.alpha, &[pattern("PO", "P-{year}-", 5)]).await?;
    let (field, message) = refusal(save(&s.alpha, &[pattern("REQ", "P-20{yy}-", 5)]).await);
    assert_eq!(field, "document_numbers.REQ.prefix");
    assert_eq!(message, "Already used by Purchase orders.");

    // Two changed rows clashing with each other are both refused.
    let errors = refusals(save(&s.alpha, &[pattern("QT", "X-", 5), pattern("MO", "X-", 5)]).await);
    assert_eq!(
        errors,
        vec![
            (
                "document_numbers.QT.prefix".to_owned(),
                "Already used by Manufacturing orders.".to_owned()
            ),
            (
                "document_numbers.MO.prefix".to_owned(),
                "Already used by Quotations and sales orders.".to_owned()
            ),
        ]
    );

    // A prefix that is another's followed only by digits could print the same numbers, either
    // way round: `PO` with 2600001 and `PO{yy}` with 00001 both give PO2600001.
    save(&s.alpha, &[pattern("QT", "A{yy}", 1)]).await?;
    let (field, message) = refusal(save(&s.alpha, &[pattern("MO", "A{yy}{month}", 5)]).await);
    assert_eq!(field, "document_numbers.MO.prefix");
    assert_eq!(message, "Already used by Quotations and sales orders.");
    let (_, message) = refusal(save(&s.alpha, &[pattern("MO", "A", 5)]).await);
    assert_eq!(message, "Already used by Quotations and sales orders.");
    // Followed by anything but digits is fine.
    save(&s.alpha, &[pattern("MO", "A{yy}-", 5), pattern("IT", "A-", 5)]).await?;

    // Swapping two types' prefixes in one save is fine; so is another company's same prefix.
    save(&s.alpha, &[pattern("PO", "REQ{yy}", 5), pattern("REQ", "PO{yy}", 5)]).await?;
    save(&s.beta, &[pattern("REQ", "P-{year}-", 5)]).await?;

    Ok(())
}

#[laravel::test]
async fn patterns_follow_the_sku_rules(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    for prefix in [
        "po-",
        "PO1",
        "P{year}1",
        "{date}-",
        "{month}-",
        "PO-{month}",
        "",
        "ABCDEFGHIJKLMNOPQRSTU",
    ] {
        let (field, message) = refusal(save(&s.alpha, &[pattern("PO", prefix, 5)]).await);
        assert_eq!(field, "document_numbers.PO.prefix", "{prefix:?}");
        assert_eq!(
            Some(message.as_str()),
            numbering::check_prefix_pattern(prefix),
            "{prefix:?}"
        );
    }
    for padding in [0, 11, -1] {
        let (field, message) = refusal(save(&s.alpha, &[pattern("PO", "PO{yy}", padding)]).await);
        assert_eq!(field, "document_numbers.PO.padding");
        assert_eq!(message, "Pick from 1 to 10 digits.");
    }
    assert_eq!(DocumentNumberFormat::query().count().await?, 0);

    // Every error of the save at once.
    let errors = refusals(save(&s.alpha, &[pattern("PO", "po-", 0), next_number("REQ", 0)]).await);
    let fields: Vec<&str> = errors.iter().map(|(field, _)| field.as_str()).collect();
    assert_eq!(
        fields,
        vec![
            "document_numbers.PO.prefix",
            "document_numbers.PO.padding",
            "document_numbers.REQ.next_number"
        ]
    );

    for prefix in ["PO{year}", "PO{yy}{month}", "PO-", "PO_{yy}.", "1PO/"] {
        save(&s.alpha, &[pattern("PO", prefix, 10)]).await?;
    }
    save(&s.alpha, &[pattern("PO", "PO{year}", 1)]).await?;
    assert_eq!(next(&s.alpha, "PO").await?, "PO20261");

    Ok(())
}

#[laravel::test]
async fn the_database_refuses_a_bad_pattern_too(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let company_id = s.alpha.id;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let now = laravel::now().timestamp();

    for (prefix, padding) in [("po-", 5), ("PO1", 5), ("PO-{month}", 5), ("PO{yy}", 0), ("PO{yy}", 11)] {
        let result = db::query!(
            "INSERT INTO document_number_formats (company_id, code, prefix, padding, created_at, updated_at) \
             VALUES ({company_id}, 'PO', {prefix}, {padding}::smallint, {now}, {now})"
        )
        .statement()
        .await;
        assert!(result.is_err(), "{prefix:?} with {padding} digits was stored");
    }
    let result = db::query!(
        "INSERT INTO document_sequences (company_id, prefix, next_number, created_at, updated_at) \
         VALUES ({company_id}, 'PO26', 1, {now}, {now})"
    )
    .statement()
    .await;
    assert!(result.is_err(), "an uppercase counter prefix was stored");

    Ok(())
}

#[laravel::test]
async fn a_failed_save_gives_its_number_back(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    let failed: laravel::Result<()> = audit::transaction(async || {
        assert_eq!(numbering::next(&s.alpha, "PO").await?, "PO2600001");
        Err(laravel::abort(422))
    })
    .await;
    assert!(failed.is_err());
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600001");

    // A refused settings save leaves the pattern and the counter as they were.
    let refused = audit::transaction(async || {
        numbering::save_document_numbers(&s.alpha, &[pattern_and_next("PO", "PO/{yy}/", 4, 50)]).await?;
        Err::<(), _>(laravel::abort(422))
    })
    .await;
    assert!(refused.is_err());
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600002");
    assert_eq!(DocumentNumberFormat::query().count().await?, 0);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The settings card's helpers
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_card_lists_every_type_with_its_next_number(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    save(&s.alpha, &[pattern("PO", "PO/{yy}/", 4)]).await?;
    for _ in 0..11 {
        next(&s.alpha, "PO").await?;
    }

    let rows = numbering::document_numberings(&s.alpha).await?;
    assert_eq!(rows.len(), numbering::DOCUMENT_TYPES.len());
    let po = &rows[0];
    assert_eq!(
        (
            po.code,
            po.label,
            po.prefix.as_str(),
            po.padding,
            po.next_number,
            po.next.as_str()
        ),
        ("PO", "Purchase orders", "PO/{yy}/", 4, 12, "PO/26/0012")
    );
    let req = &rows[1];
    assert_eq!(
        (
            req.code,
            req.prefix.as_str(),
            req.padding,
            req.next_number,
            req.next.as_str()
        ),
        ("REQ", "REQ{yy}", 5, 1, "REQ2600001")
    );

    let json = serde_json::to_value(po).expect("serializes");
    assert_eq!(json["nextNumber"], 12);
    assert_eq!(json["next"], "PO/26/0012");
    assert_eq!(json["prefix"], "PO/{yy}/");

    // Beta's rows are its own.
    let beta = numbering::document_numberings(&s.beta).await?;
    assert_eq!(
        (beta[0].prefix.as_str(), beta[0].next.as_str()),
        ("PO{yy}", "PO2600001")
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn one_save_writes_one_entry_in_alphas_log_only(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    for _ in 0..11 {
        next(&s.alpha, "PO").await?;
    }
    let before = entries("company", s.alpha.id).await?.len();
    let beta_before = entries("company", s.beta.id).await?.len();
    let mut alpha = s.alpha.clone();

    // One settings save: the SKU prefix and two document types.
    audit::transaction(async || {
        update!(alpha {
            sku_prefix: "ALP-{yy}-"
        })
        .await?;
        numbering::save_document_numbers(
            &alpha,
            &[
                DocumentNumberChange {
                    code: "PO".into(),
                    prefix: Some("PO/{yy}/".into()),
                    padding: Some(4),
                    next_number: Some(100),
                },
                next_number("REQ", 12),
            ],
        )
        .await
    })
    .await?;

    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 1, "one save, one entry");
    let log = logs.last().unwrap();
    assert_eq!(log.event, "updated");
    assert_eq!(log.company_id, Some(s.alpha.id));
    assert_eq!(
        log.changes.0,
        vec![
            change("SKU prefix", Some("P{yy}"), Some("ALP-{yy}-")),
            change("PO number prefix", Some("PO{yy}"), Some("PO/{yy}/")),
            change("PO number digits", Some("5"), Some("4")),
            change("Next PO number", Some("1"), Some("100")),
            change("Next REQ number", Some("1"), Some("12")),
        ]
    );
    assert_eq!(
        entries("company", s.beta.id).await?.len(),
        beta_before,
        "nothing in Beta's log"
    );

    // Saving the same values again writes nothing.
    save(
        &alpha,
        &[pattern_and_next("PO", "PO/{yy}/", 4, 100), pattern("REQ", "REQ{yy}", 5)],
    )
    .await?;
    assert_eq!(entries("company", s.alpha.id).await?.len(), before + 1);
    assert_eq!(
        DocumentNumberFormat::query().count().await?,
        1,
        "an unchanged default writes no row"
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Fix round 1: the migration's conversion, checks before the transaction, the settings lock
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_migrations_conversion_matches_the_default_patterns(_app: Application) -> laravel::Result<()> {
    db::query!("create temp table legacy_counters (code text not null, year int not null)")
        .statement()
        .await?;
    for document in numbering::DOCUMENT_TYPES {
        for year in [2005, 2026, 2027, 2100] {
            let code = document.code;
            db::query!("insert into legacy_counters (code, year) values ({code}, {year})")
                .statement()
                .await?;
            let converted = db::table("legacy_counters")
                .select([db::raw!(AssertSqlSafe(numbering::LEGACY_COUNTER_PREFIX_SQL.to_owned()))])
                .filter(col("code").eq(code) & col("year").eq(year))
                .first::<(String,)>()
                .await?
                .map(|(prefix,)| prefix);
            let expected =
                numbering::fill_prefix(document.default_prefix, civil::date(year as i16, 6, 1)).to_lowercase();
            assert_eq!(converted, Some(expected), "{code} in {year}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn the_checks_add_to_the_callers_errors(_app: Application) -> laravel::Result<()> {
    let mut errors = InvalidInput::new();
    errors.add("sku_prefix", "Enter a prefix.");
    numbering::check_document_number_changes(
        &[
            pattern("PO", "po-", 0),
            next_number("XYZ", 5),
            next_number("REQ", 0),
            next_number("REQ", 4),
        ],
        &mut errors,
    );
    let fields: Vec<&str> = errors.errors().keys().map(String::as_str).collect();
    assert_eq!(
        fields,
        vec![
            "sku_prefix",
            "document_numbers.PO.prefix",
            "document_numbers.PO.padding",
            "document_numbers",
            "document_numbers.REQ.next_number",
        ]
    );
    assert_eq!(
        errors.errors()["document_numbers"],
        vec!["Unknown document type.", "Send each document type once."]
    );

    let mut clean = InvalidInput::new();
    numbering::check_document_number_changes(&[pattern("PO", "PO/{yy}/", 4), next_number("REQ", 12)], &mut clean);
    assert!(clean.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_document_can_take_a_number_while_its_company_settings_are_locked(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    // The settings lock (`FOR NO KEY UPDATE`) lets the counter row's foreign key check through;
    // on one test connection this only shows that both run in one transaction.
    let number = audit::transaction(async || {
        numbering::lock_company_settings(&s.alpha).await?;
        numbering::next(&s.alpha, "PO").await
    })
    .await?;
    assert_eq!(number, "PO2600001");

    Ok(())
}
