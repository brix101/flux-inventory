//! Sprint 13 slice 4, the tester's edges for Settings → Company's Document numbers card: one
//! entry in Alpha's Audit log and none in Beta's for a SKU and PO save, no-op saves, crafted
//! bodies (odd shapes, huge numbers, invented codes never echoed), padded input, each card's
//! refusal rolling back the other, both cards' errors together, the permission matrix, the CSRF
//! guard, isolation of formats and counters, the read-alike rule on tricky pairs and the `today`
//! prop around Manila's midnight.

use crate::support::{entries, join, manager_of, member_in, page_history, product, two_companies};
use app::access::{self, Permission};
use app::audit;
use app::models::{AuditLog, Company, DocumentNumberFormat, Group, User};
use app::numbering;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

/// Mid-2026 in Manila (the factory's timezone): today's default PO prefix is PO26.
fn mid_2026(app: &Application) {
    app.travel_to(at("2026-06-01T00:00:00Z"));
}

fn lines(log: &AuditLog) -> Vec<(String, Option<String>, Option<String>)> {
    log.changes
        .0
        .iter()
        .map(|c| (c.field.clone(), c.old.clone(), c.new.clone()))
        .collect()
}

fn line(field: &str, old: &str, new: &str) -> (String, Option<String>, Option<String>) {
    (field.to_owned(), Some(old.to_owned()), Some(new.to_owned()))
}

fn form(changes: Value) -> Value {
    let mut form = json!({ "sku_prefix": "P{yy}", "sku_padding": 5 });
    for (key, value) in changes.as_object().expect("an object") {
        form[key] = value.clone();
    }
    form
}

async fn save(app: &Application, user: &User, code: &str, changes: Value) -> TestResponse {
    app.put(format!("/{code}/settings/company"))
        .acting_as(user)
        .json(form(changes))
        .await
}

fn error_keys(response: &TestResponse) -> Vec<String> {
    response.json()["errors"]
        .as_object()
        .unwrap_or_else(|| panic!("errors: {}", response.text()))
        .keys()
        .cloned()
        .collect()
}

fn messages(response: &TestResponse, field: &str) -> Vec<String> {
    response.json()["errors"][field]
        .as_array()
        .unwrap_or_else(|| panic!("errors on {field}: {}", response.text()))
        .iter()
        .map(|message| message.as_str().unwrap().to_owned())
        .collect()
}

/// Every audit entry that lists in `company`'s Audit log.
async fn log_of(company: &Company) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id) | AuditLog::owner_company_id.eq(company.id))
        .order_by(AuditLog::id)
        .get()
        .await
}

async fn format_rows(company: &Company) -> laravel::Result<Vec<DocumentNumberFormat>> {
    DocumentNumberFormat::query()
        .filter(DocumentNumberFormat::company_id.eq(company.id))
        .get()
        .await
}

async fn stored(company: &Company) -> laravel::Result<Company> {
    Company::query()
        .filter(Company::id.eq(company.id))
        .first_or_fail()
        .await
}

/// Nothing about the company's numbering changed since `logs_before` entries listed in its log.
async fn unchanged(company: &Company, logs_before: usize) -> laravel::Result<()> {
    assert!(format_rows(company).await?.is_empty(), "no format saved");
    assert_eq!(log_of(company).await?.len(), logs_before, "no history");
    assert_eq!(numbering::peek_document(company, "PO").await?, "PO2600001");
    let company = stored(company).await?;
    assert_eq!(company.sku_prefix, "P{yy}");
    assert_eq!(company.sku_padding, 5);
    assert_eq!(numbering::peek_sku(&company).await?, "P2600001");
    Ok(())
}

fn po_row(page: &laravel::inertia::AssertablePage) -> Value {
    page.prop("documentNumbers")
        .and_then(Value::as_array)
        .expect("documentNumbers")[0]
        .clone()
}

// ---------------------------------------------------------------------------------------------
// History: one entry in Alpha's Audit log, none in Beta's
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_sku_and_po_save_writes_one_entry_in_alphas_log_and_none_in_betas(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let ben = manager_of(&s.beta, "Ben Bautista", "ben@docedges.test").await?;
    let alpha_before = log_of(&s.alpha).await?.len();
    let beta_before = log_of(&s.beta).await?.len();

    save(
        &app,
        &ana,
        "alpha",
        json!({
            "sku_prefix": "ALP-{yy}-",
            "sku_padding": 6,
            "document_numbers": { "PO": { "prefix": "PO/{yy}/", "padding": 4, "next_number": 100 } },
        }),
    )
    .await
    .assert_redirect();

    let alpha_logs = log_of(&s.alpha).await?;
    assert_eq!(alpha_logs.len(), alpha_before + 1, "one entry in Alpha's log");
    let log = alpha_logs.last().unwrap();
    assert_eq!(log.record_type, "company");
    assert_eq!(log.record_id, s.alpha.id);
    assert_eq!(log.event, "updated");
    assert_eq!(log.user_name, "Ana Reyes");
    assert_eq!(
        lines(log),
        vec![
            line("SKU prefix", "P{yy}", "ALP-{yy}-"),
            line("SKU digits", "5", "6"),
            line("PO number prefix", "PO{yy}", "PO/{yy}/"),
            line("PO number digits", "5", "4"),
            line("Next PO number", "1", "100"),
        ]
    );
    assert_eq!(log_of(&s.beta).await?.len(), beta_before, "nothing in Beta's log");

    // The Audit log pages agree: Alpha lists the entry, Beta never sees it.
    let alpha_page = app.get("/alpha/settings/audit").acting_as(&ana).await;
    let alpha_page = alpha_page.assert_ok().assert_inertia();
    let rows = alpha_page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("entries");
    assert!(rows.iter().any(|row| row["id"] == json!(log.id)), "{rows:?}");
    let beta_page = app.get("/beta/settings/audit").acting_as(&ben).await;
    let beta_page = beta_page.assert_ok().assert_inertia();
    let text = beta_page.prop("entries").expect("entries").to_string();
    assert!(!text.contains("PO/{yy}/") && !text.contains("ALP-"), "{text}");

    // The settings page's History shows the same lines, and Beta's shows none of them.
    let history = page_history(&app, &ana, "/alpha/settings/company".into()).await;
    let latest = history.first().expect("an entry");
    let fields: Vec<&str> = latest["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .map(|change| change["field"].as_str().unwrap())
        .collect();
    assert_eq!(
        fields,
        [
            "SKU prefix",
            "SKU digits",
            "PO number prefix",
            "PO number digits",
            "Next PO number"
        ]
    );
    let beta_history = page_history(&app, &ben, "/beta/settings/company".into()).await;
    assert!(!json!(beta_history).to_string().contains("PO number"));

    Ok(())
}

#[laravel::test]
async fn sending_the_saved_values_writes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let before = log_of(&s.alpha).await?.len();

    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": {
            "PO": { "prefix": "PO{yy}", "padding": 5, "next_number": 1 },
            "REQ": {},
        } }),
    )
    .await
    .assert_redirect();
    save(&app, &ana, "alpha", json!({ "document_numbers": {} }))
        .await
        .assert_redirect();
    save(&app, &ana, "alpha", json!({ "document_numbers": null }))
        .await
        .assert_redirect();

    unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn a_prefix_change_alone_writes_no_digits_line(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "QT": { "prefix": "SO{yy}" } } }),
    )
    .await
    .assert_redirect();
    let log = entries("company", s.alpha.id).await?.pop().unwrap();
    assert_eq!(lines(&log), vec![line("QT number prefix", "QT{yy}", "SO{yy}")]);

    // Back to the default: the row stays, the line reads the other way, and the count continues.
    numbering::next(&s.alpha, "QT").await?;
    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "QT": { "prefix": "QT{yy}" } } }),
    )
    .await
    .assert_redirect();
    let log = entries("company", s.alpha.id).await?.pop().unwrap();
    assert_eq!(lines(&log), vec![line("QT number prefix", "SO{yy}", "QT{yy}")]);
    assert_eq!(numbering::peek_document(&s.alpha, "QT").await?, "QT2600001");
    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "QT": { "prefix": "SO{yy}" } } }),
    )
    .await
    .assert_redirect();
    assert_eq!(numbering::peek_document(&s.alpha, "QT").await?, "SO2600002");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Crafted bodies
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn odd_shapes_are_refused_without_a_server_error(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let before = log_of(&s.alpha).await?.len();

    let bodies = [
        json!(["PO"]),
        json!("PO"),
        json!(42),
        json!(true),
        json!({ "PO": "PO/{yy}/" }),
        json!({ "PO": ["PO/{yy}/"] }),
        json!({ "PO": 7 }),
        json!({ "PO": { "prefix": { "nested": "PO-" } } }),
        json!({ "PO": { "prefix": ["PO-"] } }),
        json!({ "PO": { "prefix": true } }),
        json!({ "PO": { "padding": [5] } }),
        json!({ "PO": { "padding": { "value": 5 } } }),
        json!({ "PO": { "next_number": { "value": 5 } } }),
        json!({ "PO": { "padding": null } }),
        json!({ "PO": { "prefix": null } }),
        json!({ "PO": { "next_number": null } }),
    ];
    for body in bodies {
        let response = save(&app, &ana, "alpha", json!({ "document_numbers": body })).await;
        let status = response.status().as_u16();
        assert_eq!(status, 422, "{body} gave {status}: {}", response.text());
        for key in error_keys(&response) {
            assert!(
                key == "document_numbers" || key.starts_with("document_numbers.PO"),
                "{body}: {key}"
            );
        }
    }
    unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn huge_negative_and_fractional_numbers_are_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let before = log_of(&s.alpha).await?.len();
    let digits = ["Pick from 1 to 10 digits."];
    let next = ["Pick a number from 1 to 999,999,999."];

    let paddings = [
        json!(0),
        json!(-1),
        json!(11),
        json!(32_768),
        json!(-32_769),
        json!(1e30),
        json!(5.5),
        json!("5x"),
        json!(""),
    ];
    for padding in paddings {
        let response = save(
            &app,
            &ana,
            "alpha",
            json!({ "document_numbers": { "PO": { "padding": padding } } }),
        )
        .await;
        assert_eq!(response.status().as_u16(), 422, "{padding}: {}", response.text());
        assert_eq!(error_keys(&response), ["document_numbers.PO.padding"], "{padding}");
        if padding != json!("") {
            assert_eq!(messages(&response, "document_numbers.PO.padding"), digits, "{padding}");
        }
    }
    let numbers = [
        json!(0),
        json!(-1),
        json!(1_000_000_000),
        json!(i64::MAX),
        json!(i64::MIN),
        json!(u64::MAX),
        json!(1e300),
        json!(12.5),
        json!("12abc"),
        json!("NaN"),
        json!("Infinity"),
    ];
    for number in numbers {
        let response = save(
            &app,
            &ana,
            "alpha",
            json!({ "document_numbers": { "PO": { "next_number": number } } }),
        )
        .await;
        assert_eq!(response.status().as_u16(), 422, "{number}: {}", response.text());
        assert_eq!(error_keys(&response), ["document_numbers.PO.next_number"], "{number}");
        assert_eq!(messages(&response, "document_numbers.PO.next_number"), next, "{number}");
    }
    // A huge integer written as raw JSON text, beyond any 64-bit type.
    let response = app
        .put("/alpha/settings/company")
        .acting_as(&ana)
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(
            r#"{"sku_prefix": "P{yy}", "sku_padding": 5,
                "document_numbers": {"PO": {"next_number": 123456789012345678901234567890}}}"#,
        )
        .await;
    assert_eq!(response.status().as_u16(), 422, "{}", response.text());
    unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn the_edges_of_the_ranges_are_allowed(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": {
            "PO": { "padding": 10, "next_number": 999_999_999 },
            "REQ": { "padding": 1 },
            // Exactly 20 characters, placeholders included.
            "RCPT": { "prefix": "RC.{year}.{month}/AB" },
        } }),
    )
    .await
    .assert_redirect();
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO260999999999");
    assert_eq!(numbering::peek_document(&s.alpha, "REQ").await?, "REQ261");
    assert_eq!(numbering::peek_document(&s.alpha, "RCPT").await?, "RC.2026.06/AB00001");
    // A whole number written as a float is a whole number.
    let response = save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "QT": { "padding": 6.0 } } }),
    )
    .await;
    let status = response.status().as_u16();
    assert!(matches!(status, 302 | 303 | 422), "{status}: {}", response.text());

    Ok(())
}

#[laravel::test]
async fn bad_prefixes_get_the_sku_messages(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let before = log_of(&s.alpha).await?.len();

    let cases = [
        (
            "po{yy}",
            "Use capital letters, digits, - / . _ and {year}, {yy}, {month}.",
        ),
        (
            "PO{YY}",
            "Use capital letters, digits, - / . _ and {year}, {yy}, {month}.",
        ),
        ("PÖ-", "Use capital letters, digits, - / . _ and {year}, {yy}, {month}."),
        (
            "PO {yy}",
            "Use capital letters, digits, - / . _ and {year}, {yy}, {month}.",
        ),
        (
            "PO\u{202e}-",
            "Use capital letters, digits, - / . _ and {year}, {yy}, {month}.",
        ),
        (
            "PO1",
            "End the prefix with a capital letter, one of - / . _ or {year}, {yy}, {month}, not a digit.",
        ),
        ("PO-{month}", "Use {month} together with {year} or {yy}."),
        ("ABCDEFGHIJKLMNOPQRSTU", "Use at most 20 characters."),
        (
            "{date}-",
            "Use capital letters, digits, - / . _ and {year}, {yy}, {month}.",
        ),
    ];
    for (prefix, message) in cases {
        let response = save(
            &app,
            &ana,
            "alpha",
            json!({ "document_numbers": { "PO": { "prefix": prefix } } }),
        )
        .await;
        assert_eq!(response.status().as_u16(), 422, "{prefix}: {}", response.text());
        assert_eq!(messages(&response, "document_numbers.PO.prefix"), [message], "{prefix}");
    }
    unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn a_padded_prefix_is_trimmed_like_the_page_shows_it(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;

    // The card trims for its preview and hints but sends the prefix as typed.
    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "PO": { "prefix": "  PO/{yy}/ " } } }),
    )
    .await
    .assert_redirect();
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO/26/00001");
    let log = entries("company", s.alpha.id).await?.pop().unwrap();
    assert_eq!(lines(&log), vec![line("PO number prefix", "PO{yy}", "PO/{yy}/")]);

    // Only spaces is no prefix.
    let response = save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "REQ": { "prefix": "   " } } }),
    )
    .await;
    assert_eq!(messages(&response, "document_numbers.REQ.prefix"), ["Enter a prefix."]);

    Ok(())
}

#[laravel::test]
async fn an_invented_code_never_comes_back_in_the_response(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let before = log_of(&s.alpha).await?.len();

    let long = "Q".repeat(5_000);
    let invented = [
        "ZZTOPSECRET",
        " PO",
        "PO ",
        "Po",
        "\u{420}\u{41e}", // Cyrillic "РО", looks like PO
        "PO.prefix",
        "PO\u{0}",
        "__proto__",
        "<script>alert(1)</script>",
        long.as_str(),
    ];
    for code in invented {
        // Alone, beside a valid row, and with a bad nested row of its own.
        for rows in [
            json!({ code: { "prefix": "ZZ-" } }),
            json!({ "PO": { "prefix": "PO/{yy}/" }, code: { "padding": 4 } }),
            json!({ code: { "prefix": "lower", "padding": "x", "next_number": -1 } }),
        ] {
            let response = save(&app, &ana, "alpha", json!({ "document_numbers": rows })).await;
            assert_eq!(response.status().as_u16(), 422, "{code:?}");
            assert_eq!(error_keys(&response), ["document_numbers"], "{code:?}");
            assert_eq!(messages(&response, "document_numbers"), ["Unknown document type."]);
            let body = response.text();
            let trimmed = code.trim_matches(|c: char| c.is_whitespace() || c == '\0');
            if trimmed != "PO" && trimmed.len() > 2 {
                assert!(!body.contains(trimmed), "{code:?} came back: {body}");
            }
        }
    }
    unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn every_type_changed_at_once_is_saved(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    let mut rows = serde_json::Map::new();
    for document in numbering::DOCUMENT_TYPES {
        rows.insert(
            document.code.to_owned(),
            json!({ "prefix": format!("A{}-{{yy}}-", document.code), "padding": 3, "next_number": 7 }),
        );
    }
    save(&app, &ana, "alpha", json!({ "document_numbers": rows }))
        .await
        .assert_redirect();

    assert_eq!(format_rows(&s.alpha).await?.len(), numbering::DOCUMENT_TYPES.len());
    for document in numbering::DOCUMENT_TYPES {
        assert_eq!(
            numbering::peek_document(&s.alpha, document.code).await?,
            format!("A{}-26-007", document.code)
        );
    }
    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 1, "one entry");
    assert_eq!(lines(logs.last().unwrap()).len(), 3 * numbering::DOCUMENT_TYPES.len());

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// One save: a refusal in either card rolls back the other, and errors come back together
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_document_refusal_rolls_back_the_sku_next_number(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let alpha_before = log_of(&s.alpha).await?.len();
    let beta_before = log_of(&s.beta).await?.len();
    numbering::next(&s.alpha, "PO").await?;
    numbering::next(&s.alpha, "PO").await?;

    // The SKU card's next number would also write a line in Beta's log (both share P{yy}).
    let response = save(
        &app,
        &ana,
        "alpha",
        json!({
            "sku_padding": 6,
            "next_sku_number": 500,
            "document_numbers": { "PO": { "next_number": 1 } },
        }),
    )
    .await;
    assert_eq!(error_keys(&response), ["document_numbers.PO.next_number"]);
    assert_eq!(
        messages(&response, "document_numbers.PO.next_number"),
        ["PO2600002 may already be used. Pick 3 or more."]
    );

    let alpha = stored(&s.alpha).await?;
    assert_eq!(alpha.sku_padding, 5);
    assert_eq!(numbering::peek_sku(&alpha).await?, "P2600001");
    assert_eq!(numbering::peek_sku(&s.beta).await?, "P2600001");
    assert_eq!(log_of(&s.alpha).await?.len(), alpha_before);
    assert_eq!(log_of(&s.beta).await?.len(), beta_before);

    Ok(())
}

#[laravel::test]
async fn a_sku_refusal_rolls_back_the_document_numbers(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    product(&s.alpha, "Hex bolt", "P2600120").await?;
    let before = log_of(&s.alpha).await?.len();

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({
            "next_sku_number": 120,
            "document_numbers": {
                "PO": { "prefix": "PO/{yy}/", "padding": 4, "next_number": 50 },
                "REQ": { "next_number": 9 },
            },
        }),
    )
    .await;
    assert_eq!(
        messages(&response, "next_sku_number"),
        ["P2600120 already exists. Pick 121 or more."]
    );
    assert!(format_rows(&s.alpha).await?.is_empty(), "no format saved");
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO2600001");
    assert_eq!(numbering::peek_document(&s.alpha, "REQ").await?, "REQ2600001");
    assert_eq!(log_of(&s.alpha).await?.len(), before);

    Ok(())
}

#[laravel::test]
async fn field_errors_of_both_cards_come_back_together(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({
            "sku_prefix": "P{yy}1",
            "sku_padding": 0,
            "next_sku_number": -4,
            "document_numbers": {
                "PO": { "prefix": "PO1", "padding": 0, "next_number": 0 },
                "MO": { "prefix": "" },
            },
        }),
    )
    .await;
    let mut keys = error_keys(&response);
    keys.sort();
    assert_eq!(
        keys,
        [
            "document_numbers.MO.prefix",
            "document_numbers.PO.next_number",
            "document_numbers.PO.padding",
            "document_numbers.PO.prefix",
            "next_sku_number",
            "sku_padding",
            "sku_prefix",
        ]
    );

    Ok(())
}

/// The checks that need the database (the SKU next number below an existing SKU, a document next
/// number going back, a prefix another type uses) should come back together too, so one Save
/// shows every problem.
#[laravel::test]
async fn database_checks_of_both_cards_come_back_together(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    product(&s.alpha, "Hex bolt", "P2600120").await?;
    numbering::next(&s.alpha, "PO").await?;
    numbering::next(&s.alpha, "PO").await?;

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({
            "next_sku_number": 120,
            "document_numbers": {
                "PO": { "next_number": 1 },
                "REQ": { "prefix": "PO{yy}" },
            },
        }),
    )
    .await;
    let mut keys = error_keys(&response);
    keys.sort();
    assert_eq!(
        keys,
        [
            "document_numbers.PO.next_number",
            "document_numbers.REQ.prefix",
            "next_sku_number",
        ]
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Prefixes that could read alike (the server's rule, which the card's hint mirrors)
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn prefixes_that_could_print_the_same_number_are_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;

    // (PO's pattern, REQ's pattern, refused?) in June 2026. The same table runs against
    // `prefixesReadAlike` through `prefixClash` in the card's own unit tests' style.
    let pairs = [
        ("PO-", "PO-{yy}", true),
        ("PO-{yy}", "PO-", true),
        ("PO{yy}", "PO{yy}{month}", true),
        ("PO{yy}", "PO{yy}{yy}", true),
        ("X.", "X.0{yy}", true),
        ("A", "A{year}", true),
        ("PO{yy}", "PO{year}", false),
        ("PO{yy}", "PO2{yy}", false),
        ("PO-", "PO_", false),
        ("PO{yy}-", "PO{yy}", false),
        ("PO/{yy}/", "PO/{yy}", false),
        ("P{yy}", "PO{yy}", false),
        ("PO{month}{yy}", "PO06{yy}", true),
    ];
    for (po, req, refused) in pairs {
        let response = save(
            &app,
            &ana,
            "alpha",
            json!({ "document_numbers": { "PO": { "prefix": po }, "REQ": { "prefix": req } } }),
        )
        .await;
        if refused {
            assert_eq!(response.status().as_u16(), 422, "{po} / {req}");
            // Only a changed prefix gets the error: PO's default `PO{yy}` sent again is no change.
            if po != "PO{yy}" {
                assert_eq!(
                    messages(&response, "document_numbers.PO.prefix"),
                    ["Already used by Requisitions."],
                    "{po} / {req}"
                );
            } else {
                assert_eq!(error_keys(&response), ["document_numbers.REQ.prefix"]);
            }
            assert_eq!(
                messages(&response, "document_numbers.REQ.prefix"),
                ["Already used by Purchase orders."],
                "{po} / {req}"
            );
        } else {
            let status = response.status().as_u16();
            assert!(
                status == 302 || status == 303,
                "{po} / {req}: {status} {}",
                response.text()
            );
            // Back to the defaults for the next pair.
            save(
                &app,
                &ana,
                "alpha",
                json!({ "document_numbers": { "PO": { "prefix": "PO{yy}" }, "REQ": { "prefix": "REQ{yy}" } } }),
            )
            .await
            .assert_redirect();
        }
    }

    Ok(())
}

#[laravel::test]
async fn swapping_two_types_prefixes_in_one_save_is_allowed(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "PO": { "prefix": "REQ{yy}" }, "REQ": { "prefix": "PO{yy}" } } }),
    )
    .await
    .assert_redirect();
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "REQ2600001");
    assert_eq!(numbering::peek_document(&s.alpha, "REQ").await?, "PO2600001");

    Ok(())
}

#[laravel::test]
async fn another_companys_formats_never_clash(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let ben = manager_of(&s.beta, "Ben Bautista", "ben@docedges.test").await?;

    save(
        &app,
        &ben,
        "beta",
        json!({ "document_numbers": { "REQ": { "prefix": "X{yy}" } } }),
    )
    .await
    .assert_redirect();
    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "PO": { "prefix": "X{yy}" } } }),
    )
    .await
    .assert_redirect();
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "X2600001");
    assert_eq!(numbering::peek_document(&s.beta, "REQ").await?, "X2600001");
    assert_eq!(numbering::peek_document(&s.beta, "PO").await?, "PO2600001");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Who may save
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn members_without_settings_access_get_403(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    // Carl's groups: no settings permission at all.
    let carl = member_in(
        &s.alpha,
        "Carl Cruz",
        "carl@docedges.test",
        &["sales_all", "inventory_user"],
    )
    .await?;
    let before = log_of(&s.alpha).await?.len();

    app.get("/alpha/settings/company")
        .acting_as(&carl)
        .await
        .assert_forbidden();
    save(
        &app,
        &carl,
        "alpha",
        json!({ "document_numbers": { "PO": { "prefix": "PO/{yy}/", "next_number": 9 } } }),
    )
    .await
    .assert_forbidden();
    // A refused request never reaches the field checks: a bad body still gets 403, not 422.
    save(
        &app,
        &carl,
        "alpha",
        json!({ "document_numbers": { "NOPE": { "prefix": "bad" } } }),
    )
    .await
    .assert_forbidden();
    unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn settings_view_alone_cannot_save_even_a_bad_body(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let vic = create!(User::factory() { name: "Vic Viewer", email: "vic@docedges.test" }).await?;
    join(&s.alpha, &vic).await?;
    audit::transaction(async || {
        let viewers = create!(Group {
            company_id: s.alpha.id,
            name: "Settings viewers",
        })
        .await?;
        access::set_group_permissions(&viewers, &[Permission::SettingsView]).await?;
        access::add_to_group(&viewers, &vic).await
    })
    .await?;
    let before = log_of(&s.alpha).await?.len();

    save(
        &app,
        &vic,
        "alpha",
        json!({ "document_numbers": { "ZZZ": [1, 2], "PO": { "padding": 99 } } }),
    )
    .await
    .assert_forbidden();
    unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn a_super_admin_saves_any_companys_document_numbers(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let root = create!(User::factory() { name: "Sue Super", email: "sue@docedges.test", is_super_admin: true }).await?;

    save(
        &app,
        &root,
        "beta",
        json!({ "document_numbers": { "PO": { "prefix": "BPO{yy}", "next_number": 30 } } }),
    )
    .await
    .assert_redirect();
    assert_eq!(numbering::peek_document(&s.beta, "PO").await?, "BPO2600030");
    let log = entries("company", s.beta.id).await?.pop().unwrap();
    assert_eq!(log.user_name, "Sue Super");
    assert_eq!(
        lines(&log),
        vec![
            line("PO number prefix", "PO{yy}", "BPO{yy}"),
            line("Next PO number", "1", "30"),
        ]
    );
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO2600001");

    Ok(())
}

#[laravel::test]
async fn a_cross_site_put_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let before = log_of(&s.alpha).await?.len();

    app.put("/alpha/settings/company")
        .acting_as(&ana)
        .header("sec-fetch-site", "cross-site")
        .json(form(
            json!({ "document_numbers": { "PO": { "prefix": "EVIL{yy}", "next_number": 900 } } }),
        ))
        .await
        .assert_status(419);
    app.put("/alpha/settings/company")
        .acting_as(&ana)
        .header("sec-fetch-site", "cross-site")
        .form([
            ("sku_prefix", "P{yy}"),
            ("sku_padding", "5"),
            ("document_numbers[PO][prefix]", "EVIL{yy}"),
            ("document_numbers[PO][next_number]", "900"),
        ])
        .await
        .assert_status(419);

    unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn a_same_site_form_post_saves_nested_rows(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;

    // A browser form sends numbers as text: they still count as numbers.
    app.put("/alpha/settings/company")
        .acting_as(&ana)
        .from("/alpha/settings/company")
        .form([
            ("sku_prefix", "P{yy}"),
            ("sku_padding", "5"),
            ("document_numbers[PO][prefix]", "PO/{yy}/"),
            ("document_numbers[PO][padding]", "4"),
            ("document_numbers[PO][next_number]", "12"),
        ])
        .await
        .assert_redirect();
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO/26/0012");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Isolation: Beta's page and counters never show Alpha's
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn counters_are_each_companys_own(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;
    let ben = manager_of(&s.beta, "Ben Bautista", "ben@docedges.test").await?;

    for _ in 0..11 {
        numbering::next(&s.alpha, "PO").await?;
    }
    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "REQ": { "next_number": 40 } } }),
    )
    .await
    .assert_redirect();

    let response = app.get("/beta/settings/company").acting_as(&ben).await;
    let page = response.assert_ok().assert_inertia();
    let rows = page
        .prop("documentNumbers")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows");
    assert_eq!(rows[0]["nextNumber"], 1);
    assert_eq!(rows[0]["next"], "PO2600001");
    assert_eq!(rows[1]["nextNumber"], 1);

    // Beta may set its own next PO below Alpha's: lower than Alpha's 12 is fine for Beta.
    save(
        &app,
        &ben,
        "beta",
        json!({ "document_numbers": { "PO": { "next_number": 5 } } }),
    )
    .await
    .assert_redirect();
    assert_eq!(numbering::peek_document(&s.beta, "PO").await?, "PO2600005");
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO2600012");
    assert_eq!(numbering::peek_document(&s.alpha, "REQ").await?, "REQ2600040");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The page around Manila's midnight on New Year's Eve
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_page_fills_in_manilas_new_year(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docedges.test").await?;

    // 23:59:59 on 31 December in Manila: still 2026.
    app.travel_to(at("2026-12-31T15:59:59Z"));
    numbering::next(&s.alpha, "PO").await?;
    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("today"), Some(&json!("2026-12-31")));
    assert_eq!(po_row(&page)["next"], "PO2600002");

    // 20:00 UTC is 04:00 on 1 January in Manila: a new prefix, counted from 1.
    app.travel_to(at("2026-12-31T20:00:00Z"));
    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("today"), Some(&json!("2027-01-01")));
    let po = po_row(&page);
    assert_eq!(po["next"], "PO2700001");
    assert_eq!(po["nextNumber"], 1);

    // A next number saved now is the new year's; last year's count stays.
    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "PO": { "next_number": 1 } } }),
    )
    .await
    .assert_redirect();
    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "PO": { "next_number": 3 } } }),
    )
    .await
    .assert_redirect();
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO2700003");
    let log = entries("company", s.alpha.id).await?.pop().unwrap();
    assert_eq!(lines(&log), vec![line("Next PO number", "1", "3")]);
    app.travel_to(at("2026-12-31T15:00:00Z"));
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO2600002");

    Ok(())
}
