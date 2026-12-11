//! Sprint 13 slice 4: Settings → Company's Document numbers card. The page's prop, saving rows
//! (one history entry with the SKU card's changes), field errors from the form and from the
//! engine, keys the client made up, who may save, and company isolation. The engine itself is
//! tested in `numbering`.

use crate::support::{assert_cannot_reach, entries, join, manager_of, put_in_groups, two_companies};
use app::access::{self, Permission};
use app::audit;
use app::models::{AuditLog, Company, DocumentNumberFormat, Group, User};
use app::numbering;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

/// Mid-2026 in Manila (the factory's timezone): today's default PO prefix is PO26.
fn mid_2026(app: &Application) {
    app.travel_to("2026-06-01T00:00:00Z".parse::<Timestamp>().unwrap());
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

fn messages(response: &TestResponse, field: &str) -> Vec<String> {
    response.json()["errors"][field]
        .as_array()
        .unwrap_or_else(|| panic!("errors on {field}: {}", response.json()))
        .iter()
        .map(|message| message.as_str().unwrap().to_owned())
        .collect()
}

fn error_keys(response: &TestResponse) -> Vec<String> {
    response.json()["errors"]
        .as_object()
        .expect("errors")
        .keys()
        .cloned()
        .collect()
}

/// Nothing about Alpha's numbering changed: no format rows, no history, the default next PO.
async fn nothing_saved(company: &Company, entries_before: usize) -> laravel::Result<()> {
    let rows = DocumentNumberFormat::query()
        .filter(DocumentNumberFormat::company_id.eq(company.id))
        .get()
        .await?;
    assert!(rows.is_empty(), "no format saved");
    assert_eq!(entries("company", company.id).await?.len(), entries_before);
    assert_eq!(numbering::peek_document(company, "PO").await?, "PO2600001");
    let stored = Company::query()
        .filter(Company::id.eq(company.id))
        .first_or_fail()
        .await?;
    assert_eq!(stored.sku_prefix, "P{yy}");
    Ok(())
}

/// A member of `company` whose only group holds `settings:view` alone.
async fn settings_viewer(company: &Company) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Vic Viewer", email: "vic@docnums.test" }).await?;
    join(company, &user).await?;
    audit::transaction(async || {
        let viewers = create!(Group {
            company_id: company.id,
            name: "Settings viewers",
        })
        .await?;
        access::set_group_permissions(&viewers, &[Permission::SettingsView]).await?;
        access::add_to_group(&viewers, &user).await
    })
    .await?;
    Ok(user)
}

// ---------------------------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_page_lists_every_document_type_with_its_default(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;

    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    let rows = page
        .prop("documentNumbers")
        .and_then(Value::as_array)
        .expect("documentNumbers")
        .clone();

    let codes: Vec<&str> = rows.iter().map(|row| row["code"].as_str().unwrap()).collect();
    assert_eq!(codes, ["PO", "REQ", "RCPT", "PAY", "QT", "IT", "RCV", "MO"]);
    assert_eq!(
        rows[0],
        json!({
            "code": "PO",
            "label": "Purchase orders",
            "prefix": "PO{yy}",
            "padding": 5,
            "nextNumber": 1,
            "next": "PO2600001",
        })
    );
    for (row, document) in rows.iter().zip(numbering::DOCUMENT_TYPES) {
        assert_eq!(row["label"], document.label);
        assert_eq!(row["prefix"], document.default_prefix);
        assert_eq!(row["padding"], 5);
    }

    Ok(())
}

#[laravel::test]
async fn beta_page_never_shows_alpha_formats(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    let ben = manager_of(&s.beta, "Ben Bautista", "ben@docnums.test").await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "PO": { "prefix": "ALPO/{yy}/", "padding": 4, "next_number": 40 } } }),
    )
    .await
    .assert_redirect();

    let response = app.get("/beta/settings/company").acting_as(&ben).await;
    let page = response.assert_ok().assert_inertia();
    let po = &page.prop("documentNumbers").and_then(Value::as_array).unwrap()[0];
    assert_eq!(po["prefix"], "PO{yy}");
    assert_eq!(po["padding"], 5);
    assert_eq!(po["next"], "PO2600001");
    assert!(!page.prop("documentNumbers").unwrap().to_string().contains("ALPO"));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Saving and its history
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn saving_a_row_changes_the_next_number_and_writes_one_entry(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "PO": { "prefix": "PO/{yy}/", "padding": 4 } } }),
    )
    .await
    .assert_redirect();

    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO/26/0001");
    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    let po = &page.prop("documentNumbers").and_then(Value::as_array).unwrap()[0];
    assert_eq!(po["next"], "PO/26/0001");
    assert_eq!(po["prefix"], "PO/{yy}/");
    assert_eq!(po["padding"], 4);

    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 1, "one entry");
    let log = logs.last().unwrap();
    assert_eq!(log.user_name, "Ana Reyes");
    assert_eq!(
        lines(log),
        vec![
            line("PO number prefix", "PO{yy}", "PO/{yy}/"),
            line("PO number digits", "5", "4"),
        ]
    );
    // Only PO changed: the other types keep their defaults.
    assert_eq!(numbering::peek_document(&s.alpha, "REQ").await?, "REQ2600001");

    Ok(())
}

#[laravel::test]
async fn sku_and_document_changes_in_one_save_write_one_entry(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    let before = entries("company", s.alpha.id).await?.len();
    let beta_before = entries("company", s.beta.id).await?.len();

    save(
        &app,
        &ana,
        "alpha",
        json!({
            "sku_prefix": "ALP-",
            "document_numbers": {
                "PO": { "next_number": 12 },
                "REQ": { "prefix": "RQ{yy}" },
            },
        }),
    )
    .await
    .assert_redirect();

    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 1, "one entry");
    let changed = lines(logs.last().unwrap());
    assert!(changed.contains(&line("SKU prefix", "P{yy}", "ALP-")), "{changed:?}");
    assert!(changed.contains(&line("Next PO number", "1", "12")), "{changed:?}");
    assert!(
        changed.contains(&line("REQ number prefix", "REQ{yy}", "RQ{yy}")),
        "{changed:?}"
    );
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO2600012");
    assert_eq!(numbering::peek_document(&s.alpha, "REQ").await?, "RQ2600001");
    assert_eq!(
        entries("company", s.beta.id).await?.len(),
        beta_before,
        "nothing in Beta's history"
    );

    Ok(())
}

#[laravel::test]
async fn a_label_sent_is_ignored(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "PO": { "label": "<b>Hacked</b>", "padding": 6 } } }),
    )
    .await
    .assert_redirect();

    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    let po = &page.prop("documentNumbers").and_then(Value::as_array).unwrap()[0];
    assert_eq!(po["label"], "Purchase orders");
    assert_eq!(po["padding"], 6);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Refusals: nothing is saved
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_bad_document_prefix_and_a_bad_sku_prefix_come_back_together(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({
            "sku_prefix": "alp-",
            "document_numbers": {
                "PO": { "prefix": "po-" },
                "QT": { "padding": 11, "next_number": 0 },
            },
        }),
    )
    .await;
    response.assert_invalid(&[
        "sku_prefix",
        "document_numbers.PO.prefix",
        "document_numbers.QT.padding",
        "document_numbers.QT.next_number",
    ]);
    let pattern = "Use capital letters, digits, - / . _ and {year}, {yy}, {month}.";
    assert_eq!(messages(&response, "sku_prefix"), [pattern]);
    assert_eq!(messages(&response, "document_numbers.PO.prefix"), [pattern]);
    assert_eq!(
        messages(&response, "document_numbers.QT.padding"),
        ["Pick from 1 to 10 digits."]
    );
    assert_eq!(
        messages(&response, "document_numbers.QT.next_number"),
        ["Pick a number from 1 to 999,999,999."]
    );
    nothing_saved(&s.alpha, before).await
}

#[laravel::test]
async fn odd_types_get_the_page_messages(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({
            "document_numbers": {
                "PO": { "padding": "five", "next_number": 4.5 },
                "REQ": { "padding": 99999, "next_number": "lots" },
                "RCPT": { "prefix": 12, "next_number": 1_000_000_000 },
                "PAY": { "prefix": "" },
            },
        }),
    )
    .await;
    let digits = ["Pick from 1 to 10 digits."];
    let next = ["Pick a number from 1 to 999,999,999."];
    assert_eq!(messages(&response, "document_numbers.PO.padding"), digits);
    assert_eq!(messages(&response, "document_numbers.PO.next_number"), next);
    assert_eq!(messages(&response, "document_numbers.REQ.padding"), digits);
    assert_eq!(messages(&response, "document_numbers.REQ.next_number"), next);
    assert_eq!(
        messages(&response, "document_numbers.RCPT.prefix"),
        ["Use capital letters, digits, - / . _ and {year}, {yy}, {month}."]
    );
    assert_eq!(messages(&response, "document_numbers.RCPT.next_number"), next);
    assert_eq!(messages(&response, "document_numbers.PAY.prefix"), ["Enter a prefix."]);
    nothing_saved(&s.alpha, before).await
}

#[laravel::test]
async fn an_unknown_code_is_refused_without_echoing_it(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    for unknown in ["XYZ", "po", "<img src=x>", ""] {
        let response = save(
            &app,
            &ana,
            "alpha",
            json!({
                "document_numbers": {
                    "PO": { "prefix": "PO/{yy}/" },
                    unknown: { "prefix": "bad", "padding": "x" },
                },
            }),
        )
        .await;
        response.assert_invalid(&["document_numbers"]);
        assert_eq!(messages(&response, "document_numbers"), ["Unknown document type."]);
        let body = response.text();
        assert!(
            unknown.is_empty() || !body.contains(&format!("document_numbers.{unknown}")),
            "{body}"
        );
        assert_eq!(error_keys(&response), ["document_numbers"], "{unknown:?}");
    }
    let response = save(&app, &ana, "alpha", json!({ "document_numbers": ["PO"] })).await;
    assert_eq!(messages(&response, "document_numbers"), ["Unknown document type."]);

    nothing_saved(&s.alpha, before).await
}

#[laravel::test]
async fn a_repeated_code_counts_once(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    // A JSON object can't hold a key twice: the request keeps one of them, never both.
    app.put("/alpha/settings/company")
        .acting_as(&ana)
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(
            r#"{"sku_prefix": "P{yy}", "sku_padding": 5, "document_numbers": {
                "PO": {"prefix": "PA-"}, "PO": {"prefix": "PB-"}}}"#,
        )
        .await
        .assert_redirect();

    let rows = DocumentNumberFormat::query()
        .filter(DocumentNumberFormat::company_id.eq(s.alpha.id))
        .get()
        .await?;
    assert_eq!(rows.len(), 1);
    assert!(["PA-", "PB-"].contains(&rows[0].prefix.as_str()));
    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 1);
    assert_eq!(lines(logs.last().unwrap()).len(), 1, "one prefix line");

    Ok(())
}

#[laravel::test]
async fn more_rows_than_types_are_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    let mut rows = serde_json::Map::new();
    for document in numbering::DOCUMENT_TYPES {
        rows.insert(document.code.to_owned(), json!({ "padding": 6 }));
    }
    rows.insert("EXTRA".to_owned(), json!({ "padding": 6 }));
    let response = save(&app, &ana, "alpha", json!({ "document_numbers": rows })).await;
    response.assert_invalid(&["document_numbers"]);
    assert_eq!(messages(&response, "document_numbers"), ["Unknown document type."]);
    assert_eq!(error_keys(&response), ["document_numbers"]);
    nothing_saved(&s.alpha, before).await
}

#[laravel::test]
async fn the_next_number_cannot_go_back(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    save(
        &app,
        &ana,
        "alpha",
        json!({ "document_numbers": { "PO": { "next_number": 12 } } }),
    )
    .await
    .assert_redirect();
    let before = entries("company", s.alpha.id).await?.len();

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "ALP-", "document_numbers": { "PO": { "next_number": 5 } } }),
    )
    .await;
    assert_eq!(
        messages(&response, "document_numbers.PO.next_number"),
        ["PO2600011 may already be used. Pick 12 or more."]
    );
    assert_eq!(numbering::peek_document(&s.alpha, "PO").await?, "PO2600012");
    assert_eq!(entries("company", s.alpha.id).await?.len(), before);
    let stored = Company::query()
        .filter(Company::id.eq(s.alpha.id))
        .first_or_fail()
        .await?;
    assert_eq!(stored.sku_prefix, "P{yy}", "the SKU change rolled back too");

    Ok(())
}

#[laravel::test]
async fn a_type_cannot_take_another_types_prefix(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "ALP-", "document_numbers": { "REQ": { "prefix": "PO{yy}" } } }),
    )
    .await;
    assert_eq!(
        messages(&response, "document_numbers.REQ.prefix"),
        ["Already used by Purchase orders."]
    );
    nothing_saved(&s.alpha, before).await
}

// ---------------------------------------------------------------------------------------------
// Who may save
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn settings_view_alone_cannot_save(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let vic = settings_viewer(&s.alpha).await?;
    let before = entries("company", s.alpha.id).await?.len();

    let response = app.get("/alpha/settings/company").acting_as(&vic).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("documentNumbers").and_then(Value::as_array).map(Vec::len),
        Some(8)
    );

    save(
        &app,
        &vic,
        "alpha",
        json!({ "document_numbers": { "PO": { "prefix": "PO/{yy}/", "next_number": 50 } } }),
    )
    .await
    .assert_forbidden();
    nothing_saved(&s.alpha, before).await
}

#[laravel::test]
async fn ana_cannot_save_beta_numbers(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["sales_own", "inventory_user"]).await?;
    let before = entries("company", s.beta.id).await?.len();

    save(
        &app,
        &ana,
        "beta",
        json!({ "document_numbers": { "PO": { "prefix": "PO/{yy}/" } } }),
    )
    .await
    .assert_forbidden();
    nothing_saved(&s.beta, before).await
}

#[laravel::test]
async fn a_non_member_cannot_reach_another_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@docnums.test").await?;
    let before = entries("company", s.beta.id).await?.len();

    assert_cannot_reach(&app, &ana, "/beta/settings/company").await;
    let status = save(
        &app,
        &ana,
        "beta",
        json!({ "document_numbers": { "PO": { "next_number": 40 } } }),
    )
    .await
    .status()
    .as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    nothing_saved(&s.beta, before).await
}
