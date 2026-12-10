//! Sprint 13 slice 4 (editable document number sequences), independent tests (tester): the
//! migration's conversion of old counter rows, date rollovers at Manila midnight, separators,
//! swapped and taken-over prefixes, history on unchanged and partial saves, padding growth,
//! concurrency, isolation between companies, and exact codes.

use std::collections::HashSet;

use crate::support::{entries, two_companies};
use app::audit::{self, FieldChange};
use app::models::{AuditLog, Company, DocumentNumberFormat};
use app::numbering::{self, DocumentNumberChange};
use laravel::db;
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::InvalidInput;

#[path = "../../database/migrations/2026_12_06_000001_create_document_sequences_table.rs"]
mod old_sequences_migration;

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

async fn next(company: &Company, code: &str) -> laravel::Result<String> {
    audit::transaction(async || numbering::next(company, code).await).await
}

/// The card's "Next: PO2600042" for one type, without taking it.
async fn peek(company: &Company, code: &str) -> laravel::Result<String> {
    let rows = numbering::document_numberings(company).await?;
    Ok(rows
        .into_iter()
        .find(|row| row.code == code)
        .expect("a registered type")
        .next)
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

fn next_number(code: &str, number: i64) -> DocumentNumberChange {
    DocumentNumberChange {
        code: code.to_owned(),
        next_number: Some(number),
        ..DocumentNumberChange::default()
    }
}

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

fn change(field: &str, old: &str, new: &str) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old: Some(old.to_owned()),
        new: Some(new.to_owned()),
    }
}

/// Every audit entry that lists in the company's Audit log (its own or as an owner).
async fn audit_log_size(company: &Company) -> laravel::Result<u64> {
    AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id) | AuditLog::owner_company_id.eq(company.id))
        .count()
        .await
}

async fn counter_rows(company: &Company) -> laravel::Result<Vec<(String, i64)>> {
    #[derive(db::FromRow)]
    struct Row {
        prefix: String,
        next_number: i64,
    }
    let company_id = company.id;
    Ok(
        db::query!(
            "SELECT prefix, next_number FROM document_sequences WHERE company_id = {company_id} ORDER BY prefix"
        )
        .select_as::<Row>()
        .await?
        .into_iter()
        .map(|row| (row.prefix, row.next_number))
        .collect(),
    )
}

// ---------------------------------------------------------------------------------------------
// The migration
// ---------------------------------------------------------------------------------------------

/// Rebuilds the old (company, code, year) counter table inside the test's transaction (with the
/// real Sprint 3 migration), fills it the way Sprint 3's `numbering::next` did, and converts it
/// with the slice 4 migration's steps and its frozen `LEGACY_COUNTER_PREFIX_SQL`. The migration
/// file itself names `crate::numbering`, so it can't be compiled into the test binary.
#[laravel::test]
async fn the_migration_converts_old_counter_rows(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    let mut tx = db::default_connection()?.begin().await?;
    tx.query("drop table document_sequences").statement().await?;
    old_sequences_migration::migrate(&mut tx).await?;
    let (alpha, beta) = (s.alpha.id, s.beta.id);
    for (company_id, code, year, next_number) in [
        (alpha, "PO", 2026, 7_i64),
        (alpha, "QT", 2026, 3),
        (alpha, "PO", 2025, 40),
        (alpha, "RCPT", 2009, 2),
        (beta, "PO", 2026, 12),
    ] {
        tx.query(
            "insert into document_sequences (company_id, code, year, next_number, created_at, updated_at) \
             values ($1, $2, $3, $4, now(), now())",
        )
        .bind(company_id)
        .bind(code)
        .bind(year)
        .bind(next_number)
        .statement()
        .await?;
    }
    tx.query("alter table document_sequences add column prefix varchar(32)")
        .statement()
        .await?;
    let convert = format!(
        "update document_sequences set prefix = {}",
        numbering::LEGACY_COUNTER_PREFIX_SQL
    );
    tx.query(db::sqlx::AssertSqlSafe(convert)).statement().await?;
    for statement in [
        "alter table document_sequences drop column code, drop column year",
        "alter table document_sequences alter column prefix set not null",
        "alter table document_sequences add constraint document_sequences_company_id_prefix_unique \
         unique (company_id, prefix)",
        "alter table document_sequences add constraint document_sequences_prefix_check \
         check (prefix = lower(prefix))",
    ] {
        tx.query(statement).statement().await?;
    }
    tx.commit().await?;

    assert_eq!(
        counter_rows(&s.alpha).await?,
        vec![
            ("po25".to_owned(), 40),
            ("po26".to_owned(), 7),
            ("qt26".to_owned(), 3),
            ("rcpt09".to_owned(), 2),
        ]
    );
    assert_eq!(counter_rows(&s.beta).await?, vec![("po26".to_owned(), 12)]);

    assert_eq!(next(&s.alpha, "PO").await?, "PO2600007");
    assert_eq!(next(&s.alpha, "QT").await?, "QT2600003");
    assert_eq!(next(&s.alpha, "REQ").await?, "REQ2600001");
    assert_eq!(next(&s.beta, "PO").await?, "PO2600012");
    assert_eq!(numbering::peek_document_number(&s.alpha, "PO").await?, 8);

    // The new constraints hold on the converted table.
    let now = laravel::now().timestamp();
    let duplicate = db::query!(
        "INSERT INTO document_sequences (company_id, prefix, next_number, created_at, updated_at) \
         VALUES ({alpha}, 'po26', 1, {now}, {now})"
    )
    .statement()
    .await;
    assert!(duplicate.is_err(), "one counter per company and prefix");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_new_month_starts_at_manila_midnight(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2027-01-31T10:00:00Z"));
    save(&s.alpha, &[pattern("PO", "PO{yy}{month}-", 3)]).await?;

    // 15:59:59 UTC is 23:59:59 on 31 January in Manila.
    app.travel_to(at("2027-01-31T15:59:59Z"));
    assert_eq!(next(&s.alpha, "PO").await?, "PO2701-001");
    assert_eq!(next(&s.alpha, "PO").await?, "PO2701-002");

    // 16:00 UTC is midnight, 1 February, in Manila.
    app.travel_to(at("2027-01-31T16:00:00Z"));
    assert_eq!(peek(&s.alpha, "PO").await?, "PO2702-001");
    assert_eq!(next(&s.alpha, "PO").await?, "PO2702-001");

    // A late document dated back in January continues January's count.
    app.travel_to(at("2027-01-31T15:00:00Z"));
    assert_eq!(next(&s.alpha, "PO").await?, "PO2701-003");

    Ok(())
}

#[laravel::test]
async fn the_year_placeholder_fills_in_four_digits(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-12-31T15:59:59Z"));
    save(&s.alpha, &[pattern("QT", "Q{year}/", 4)]).await?;
    assert_eq!(next(&s.alpha, "QT").await?, "Q2026/0001");

    app.travel_to(at("2026-12-31T16:00:00Z"));
    assert_eq!(next(&s.alpha, "QT").await?, "Q2027/0001");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Patterns
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn separators_fill_in_and_count(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-03-05T00:00:00Z"));

    save(
        &s.alpha,
        &[
            pattern("PO", "PO.{yy}.", 5),
            pattern("REQ", "RQ_{year}_", 3),
            pattern("RCPT", "R/{yy}/{month}/", 4),
            pattern("PAY", "PAY-", 2),
        ],
    )
    .await?;

    assert_eq!(next(&s.alpha, "PO").await?, "PO.26.00001");
    assert_eq!(next(&s.alpha, "REQ").await?, "RQ_2026_001");
    assert_eq!(next(&s.alpha, "RCPT").await?, "R/26/03/0001");
    assert_eq!(next(&s.alpha, "PAY").await?, "PAY-01");
    assert_eq!(next(&s.alpha, "PO").await?, "PO.26.00002");
    assert_eq!(
        counter_rows(&s.alpha).await?,
        vec![
            ("pay-".to_owned(), 2),
            ("po.26.".to_owned(), 3),
            ("r/26/03/".to_owned(), 2),
            ("rq_2026_".to_owned(), 2),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn padding_grows_past_its_digits(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    save(
        &s.alpha,
        &[DocumentNumberChange {
            next_number: Some(999),
            ..pattern("MO", "MO-", 3)
        }],
    )
    .await?;
    assert_eq!(next(&s.alpha, "MO").await?, "MO-999");
    assert_eq!(next(&s.alpha, "MO").await?, "MO-1000");

    // One digit and ten digits.
    save(&s.alpha, &[pattern("IT", "IT-", 1), pattern("RCV", "RCV-", 10)]).await?;
    assert_eq!(next(&s.alpha, "IT").await?, "IT-1");
    assert_eq!(next(&s.alpha, "RCV").await?, "RCV-0000000001");

    Ok(())
}

#[laravel::test]
async fn swapping_two_types_prefixes_continues_each_prefixs_count(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let mut issued = HashSet::new();
    for _ in 0..3 {
        issued.insert(next(&s.alpha, "PO").await?);
    }
    for _ in 0..2 {
        issued.insert(next(&s.alpha, "REQ").await?);
    }

    save(&s.alpha, &[pattern("PO", "REQ{yy}", 5), pattern("REQ", "PO{yy}", 5)]).await?;

    let po = next(&s.alpha, "PO").await?;
    let req = next(&s.alpha, "REQ").await?;
    assert_eq!((po.as_str(), req.as_str()), ("REQ2600003", "PO2600004"));
    assert!(issued.insert(po) && issued.insert(req), "no number handed out twice");

    Ok(())
}

#[laravel::test]
async fn a_type_may_take_over_a_prefix_another_type_left_in_the_same_save(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600001");

    save(&s.alpha, &[pattern("PO", "PUR-", 5), pattern("REQ", "PO{yy}", 5)]).await?;

    assert_eq!(next(&s.alpha, "PO").await?, "PUR-00001");
    assert_eq!(
        next(&s.alpha, "REQ").await?,
        "PO2600002",
        "continues the prefix, never reuses"
    );

    Ok(())
}

#[laravel::test]
async fn a_pattern_equal_to_another_types_default_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    for (code, prefix, label) in [
        ("PO", "REQ{yy}", "Requisitions"),
        ("MO", "QT{yy}", "Quotations and sales orders"),
        ("PAY", "RCV{yy}", "Customer payments"),
    ] {
        let errors = refusals(save(&s.alpha, &[pattern(code, prefix, 5)]).await);
        assert_eq!(
            errors,
            vec![(
                format!("document_numbers.{code}.prefix"),
                format!("Already used by {label}.")
            )]
        );
    }
    assert_eq!(DocumentNumberFormat::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn only_a_digit_change_writes_only_the_digits_line(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let before = entries("company", s.alpha.id).await?.len();

    save(
        &s.alpha,
        &[DocumentNumberChange {
            code: "PO".into(),
            padding: Some(7),
            ..DocumentNumberChange::default()
        }],
    )
    .await?;

    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 1);
    assert_eq!(
        logs.last().unwrap().changes.0,
        vec![change("PO number digits", "5", "7")]
    );
    assert_eq!(next(&s.alpha, "PO").await?, "PO260000001");

    Ok(())
}

#[laravel::test]
async fn an_empty_or_unchanged_save_writes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    next(&s.alpha, "PO").await?;
    let before = audit_log_size(&s.alpha).await?;

    save(&s.alpha, &[]).await?;
    save(
        &s.alpha,
        &[
            DocumentNumberChange {
                code: "QT".into(),
                ..DocumentNumberChange::default()
            },
            pattern("REQ", "REQ{yy}", 5),
            next_number("PO", 2),
        ],
    )
    .await?;

    assert_eq!(audit_log_size(&s.alpha).await?, before);
    assert_eq!(DocumentNumberFormat::query().count().await?, 0);
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600002");

    Ok(())
}

#[laravel::test]
async fn a_refused_save_writes_no_history_and_no_counter(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    let before = audit_log_size(&s.alpha).await?;

    // A good row and a bad one: nothing of either is saved.
    refusals(
        save(
            &s.alpha,
            &[
                DocumentNumberChange {
                    next_number: Some(40),
                    ..pattern("PO", "PO/{yy}/", 4)
                },
                pattern("REQ", "PO/{yy}/", 4),
            ],
        )
        .await,
    );

    assert_eq!(audit_log_size(&s.alpha).await?, before);
    assert_eq!(DocumentNumberFormat::query().count().await?, 0);
    assert!(counter_rows(&s.alpha).await?.is_empty(), "no counter row left behind");
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600001");

    Ok(())
}

#[laravel::test]
async fn switching_back_to_the_default_keeps_a_row_and_logs_the_way_back(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    save(&s.alpha, &[pattern("PO", "PO/{yy}/", 4)]).await?;
    save(&s.alpha, &[pattern("PO", "PO{yy}", 5)]).await?;

    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(
        logs.last().unwrap().changes.0,
        vec![
            change("PO number prefix", "PO/{yy}/", "PO{yy}"),
            change("PO number digits", "4", "5"),
        ]
    );
    assert_eq!(
        numbering::document_format(&s.alpha, "PO").await?,
        numbering::document_type("PO").unwrap().default_format()
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Codes
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn codes_are_exact_everywhere(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    for code in ["po", "Po", " PO", "PO ", "REQS"] {
        assert!(numbering::document_format(&s.alpha, code).await.is_err(), "{code:?}");
        assert!(
            numbering::peek_document_number(&s.alpha, code).await.is_err(),
            "{code:?}"
        );
        assert!(next(&s.alpha, code).await.is_err(), "{code:?}");
        let errors = refusals(save(&s.alpha, &[next_number(code, 5)]).await);
        assert_eq!(
            errors,
            vec![("document_numbers".to_owned(), "Unknown document type.".to_owned())]
        );
    }
    assert!(counter_rows(&s.alpha).await?.is_empty());
    assert_eq!(DocumentNumberFormat::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn peeking_takes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    for _ in 0..3 {
        assert_eq!(peek(&s.alpha, "PO").await?, "PO2600001");
        numbering::document_numberings(&s.alpha).await?;
    }
    assert!(counter_rows(&s.alpha).await?.is_empty());
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600001");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Isolation
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn alphas_save_leaves_beta_untouched(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    next(&s.beta, "PO").await?;
    let beta_log = audit_log_size(&s.beta).await?;
    let beta_counters = counter_rows(&s.beta).await?;
    let beta_numberings = numbering::document_numberings(&s.beta).await?;

    // Both use the default `PO{yy}`, so the same text "po26": still each company's own counter.
    save(&s.alpha, &[next_number("PO", 100), pattern("REQ", "R-", 3)]).await?;
    assert_eq!(next(&s.alpha, "PO").await?, "PO2600100");

    assert_eq!(audit_log_size(&s.beta).await?, beta_log, "nothing in Beta's Audit log");
    assert_eq!(counter_rows(&s.beta).await?, beta_counters);
    assert_eq!(numbering::document_numberings(&s.beta).await?, beta_numberings);
    assert_eq!(next(&s.beta, "PO").await?, "PO2600002");
    assert_eq!(next(&s.beta, "REQ").await?, "REQ2600001");
    let beta_rows = DocumentNumberFormat::query()
        .filter(DocumentNumberFormat::company_id.eq(s.beta.id))
        .count()
        .await?;
    assert_eq!(beta_rows, 0);

    // Alpha's entry lists in Alpha's Audit log, as Alpha's.
    let log = entries("company", s.alpha.id).await?.pop().unwrap();
    assert_eq!(log.company_id, Some(s.alpha.id));
    assert!(log.owner_company_id.is_none_or(|owner| owner == s.alpha.id));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Concurrency (one test connection: this checks each transaction gets its own number)
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn numbers_taken_at_once_in_two_companies_are_all_different(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));
    save(&s.alpha, &[pattern("PO", "PO/{yy}/", 4)]).await?;

    let handles: Vec<_> = (0..40)
        .map(|i| {
            let company = if i % 2 == 0 { s.alpha.clone() } else { s.beta.clone() };
            task::spawn(async move { next(&company, "PO").await })
        })
        .collect();
    let mut numbers = HashSet::new();
    for handle in handles {
        numbers.insert(handle.await??);
    }

    assert_eq!(numbers.len(), 40);
    assert!(numbers.contains("PO/26/0020") && !numbers.contains("PO/26/0021"));
    assert!(numbers.contains("PO2600020") && !numbers.contains("PO2600021"));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Two types reading alike
// ---------------------------------------------------------------------------------------------

/// The rule "two types can't fill in the same prefix" compares the filled-in prefixes only, so a
/// prefix that is another's plus digits passes, and with a next number set by hand a PO and a
/// requisition get the same number in one company.
#[laravel::test]
async fn two_types_never_hand_out_the_same_number(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-06-01T00:00:00Z"));

    let saved = save(
        &s.alpha,
        &[
            DocumentNumberChange {
                next_number: Some(2_600_001),
                ..pattern("PO", "PO-", 5)
            },
            pattern("REQ", "PO-{yy}", 5),
        ],
    )
    .await;
    if saved.is_err() {
        return Ok(()); // refused: fine
    }
    let po = next(&s.alpha, "PO").await?;
    let req = next(&s.alpha, "REQ").await?;
    assert_ne!(po, req, "a PO and a requisition read alike");

    Ok(())
}
