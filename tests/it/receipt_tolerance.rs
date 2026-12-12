//! Sprint 15 slice 4: the over-receipt tolerance on Settings → Company's Receiving card. The
//! page's prop, saving it with the page's one Save (sent only when changed), its field errors,
//! who may save it, its history line and that it stays in its own company. The cap it gives a
//! receipt is tested with the receiving engine.

use crate::support::{entries, join, manager_of, page_history, put_in_groups, two_companies};
use app::access::{self, Permission};
use app::audit;
use app::models::{AuditLog, Company, Group, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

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

fn decimal(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

async fn tolerance(company: &Company) -> laravel::Result<Decimal> {
    Ok(Company::query()
        .filter(Company::id.eq(company.id))
        .first_or_fail()
        .await?
        .receipt_tolerance)
}

/// A member of `company` whose only group is a custom one holding `settings:view` alone.
async fn settings_viewer(company: &Company) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Vic Viewer", email: "vic@viewer.test" }).await?;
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

/// The page's Save: the Products card's fields as loaded, plus `changes`.
async fn save(app: &Application, user: &User, code: &str, changes: Value) -> TestResponse {
    let mut form = json!({ "sku_prefix": "P{yy}", "sku_padding": 5 });
    for (key, value) in changes.as_object().expect("an object") {
        form[key] = value.clone();
    }
    app.put(format!("/{code}/settings/company"))
        .acting_as(user)
        .json(form)
        .await
}

const MESSAGE: &str = "Enter a percentage from 0 to 100, with up to 2 decimals.";

// ---------------------------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_page_shows_the_tolerance_with_two_decimals(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;

    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("receiving"), Some(&json!({ "receiptTolerance": "0.00" })));

    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2.5" }))
        .await
        .assert_redirect();
    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("receiving.receiptTolerance"), Some(&json!("2.50")));

    Ok(())
}

#[laravel::test]
async fn settings_view_alone_sees_the_tolerance(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let vic = settings_viewer(&s.alpha).await?;

    let response = app.get("/alpha/settings/company").acting_as(&vic).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("receiving.receiptTolerance"), Some(&json!("0.00")));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Saving and its history
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn saving_two_percent_logs_one_line(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2.00" }))
        .await
        .assert_redirect();

    assert_eq!(tolerance(&s.alpha).await?, decimal("2"));
    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 1, "one entry");
    let log = logs.last().unwrap();
    assert_eq!(log.event, "updated");
    assert_eq!(log.user_name, "Ana Reyes");
    assert_eq!(lines(log), vec![line("Over-receipt tolerance (%)", "0.00", "2.00")]);

    // In the page's History aside too.
    let history = page_history(&app, &ana, "/alpha/settings/company".to_owned()).await;
    assert!(
        history.iter().any(|entry| entry["id"].as_i64() == Some(log.id)),
        "the save is in the History aside"
    );

    Ok(())
}

#[laravel::test]
async fn a_whole_number_or_one_decimal_is_logged_with_two(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;

    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2" }))
        .await
        .assert_redirect();
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "7.5" }))
        .await
        .assert_redirect();

    let logs = entries("company", s.alpha.id).await?;
    let saved: Vec<_> = logs.iter().rev().take(2).rev().flat_map(lines).collect();
    assert_eq!(
        saved,
        vec![
            line("Over-receipt tolerance (%)", "0.00", "2.00"),
            line("Over-receipt tolerance (%)", "2.00", "7.50"),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn the_tolerance_joins_the_products_change_in_one_entry(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_padding": 6, "receipt_tolerance": "1.25" }),
    )
    .await
    .assert_redirect();

    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 1, "one entry");
    assert_eq!(
        lines(logs.last().unwrap()),
        vec![
            line("SKU digits", "5", "6"),
            line("Over-receipt tolerance (%)", "0.00", "1.25"),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn zero_and_one_hundred_are_accepted(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;

    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "100" }))
        .await
        .assert_redirect();
    assert_eq!(tolerance(&s.alpha).await?, decimal("100"));

    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "0" }))
        .await
        .assert_redirect();
    assert_eq!(tolerance(&s.alpha).await?, decimal("0"));

    // A JSON number works as well as a string.
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": 2.25 }))
        .await
        .assert_redirect();
    assert_eq!(tolerance(&s.alpha).await?, decimal("2.25"));

    Ok(())
}

#[laravel::test]
async fn bad_tolerances_are_refused_on_the_field(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2" }))
        .await
        .assert_redirect();
    let before = entries("company", s.alpha.id).await?.len();

    // Blank is refused like the page's other blank number fields ("Enter the next number."),
    // never read as 0 or as unchanged.
    for bad in [
        json!("-0.01"),
        json!("100.01"),
        json!("1.234"),
        json!("1e2"),
        json!("abc"),
        json!(""),
        json!(null),
        json!(-1),
        json!(101),
        json!(true),
        json!([]),
    ] {
        let response = save(&app, &ana, "alpha", json!({ "receipt_tolerance": bad })).await;
        response.assert_invalid(&["receipt_tolerance"]);
        assert_eq!(
            response.json()["errors"]["receipt_tolerance"][0],
            json!(MESSAGE),
            "{bad}"
        );
    }

    assert_eq!(tolerance(&s.alpha).await?, decimal("2"));
    assert_eq!(entries("company", s.alpha.id).await?.len(), before);

    Ok(())
}

#[laravel::test]
async fn a_bad_tolerance_saves_nothing_else(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_padding": 7, "receipt_tolerance": "101" }),
    )
    .await
    .assert_invalid(&["receipt_tolerance"]);

    let alpha = Company::query()
        .filter(Company::id.eq(s.alpha.id))
        .first_or_fail()
        .await?;
    assert_eq!(alpha.sku_padding, 5);

    Ok(())
}

#[laravel::test]
async fn a_browser_save_that_fails_goes_back_with_the_error(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;

    app.put("/alpha/settings/company")
        .acting_as(&ana)
        .from("/alpha/settings/company")
        .form([
            ("sku_prefix", "P{yy}"),
            ("sku_padding", "5"),
            ("receipt_tolerance", "1e2"),
        ])
        .await
        .assert_redirect_back_with_errors(&["receipt_tolerance"]);
    assert_eq!(tolerance(&s.alpha).await?, decimal("0"));

    Ok(())
}

#[laravel::test]
async fn left_out_or_the_same_value_writes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2" }))
        .await
        .assert_redirect();
    let before = entries("company", s.alpha.id).await?.len();

    save(&app, &ana, "alpha", json!({})).await.assert_redirect();
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2.00" }))
        .await
        .assert_redirect();

    assert_eq!(tolerance(&s.alpha).await?, decimal("2"));
    assert_eq!(entries("company", s.alpha.id).await?.len(), before);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Who may save it, and which company
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn settings_view_alone_cannot_save_the_tolerance(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let vic = settings_viewer(&s.alpha).await?;
    let before = entries("company", s.alpha.id).await?.len();

    save(&app, &vic, "alpha", json!({ "receipt_tolerance": "2" }))
        .await
        .assert_forbidden();

    assert_eq!(tolerance(&s.alpha).await?, decimal("0"));
    assert_eq!(entries("company", s.alpha.id).await?.len(), before);

    Ok(())
}

#[laravel::test]
async fn alpha_tolerance_stays_in_alpha(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;
    let ben = manager_of(&s.beta, "Ben Bautista", "ben@tolerance.test").await?;
    let beta_before = entries("company", s.beta.id).await?.len();

    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2" }))
        .await
        .assert_redirect();

    assert_eq!(tolerance(&s.beta).await?, decimal("0"));
    assert_eq!(entries("company", s.beta.id).await?.len(), beta_before);
    let response = app.get("/beta/settings/company").acting_as(&ben).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("receiving.receiptTolerance"), Some(&json!("0.00")));

    // Ana can't set Beta's, and Ben can't set Alpha's.
    save(&app, &ana, "beta", json!({ "receipt_tolerance": "5" }))
        .await
        .assert_forbidden();
    save(&app, &ben, "alpha", json!({ "receipt_tolerance": "5" }))
        .await
        .assert_forbidden();
    assert_eq!(tolerance(&s.alpha).await?, decimal("2"));
    assert_eq!(tolerance(&s.beta).await?, decimal("0"));

    Ok(())
}

#[laravel::test]
async fn a_plain_member_of_beta_cannot_save_beta(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["sales_own", "inventory_user"]).await?;

    save(&app, &ana, "beta", json!({ "receipt_tolerance": "5" }))
        .await
        .assert_forbidden();
    assert_eq!(tolerance(&s.beta).await?, decimal("0"));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Two people saving
// ---------------------------------------------------------------------------------------------

/// Both loaded the page at 0.00 with the default SKU pattern. Ana saves the tolerance; Ben, from
/// his older page, saves the digits and a document number. His save sends no tolerance (it
/// didn't change on his page), so hers stays, and both changes are kept. Saves lock the
/// company's settings row (`numbering::lock_company_settings`) and re-read the company under it.
#[laravel::test]
async fn a_second_save_from_an_older_page_keeps_the_tolerance(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tolerance.test").await?;
    let ben = manager_of(&s.alpha, "Ben Bautista", "ben@tolerance.test").await?;

    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2" }))
        .await
        .assert_redirect();
    save(
        &app,
        &ben,
        "alpha",
        json!({ "sku_padding": 6, "document_numbers": { "PO": { "padding": 6 } } }),
    )
    .await
    .assert_redirect();

    let alpha = Company::query()
        .filter(Company::id.eq(s.alpha.id))
        .first_or_fail()
        .await?;
    assert_eq!(alpha.receipt_tolerance, decimal("2"));
    assert_eq!(alpha.sku_padding, 6);

    // And the other way round: a tolerance save keeps the digits Ben just set.
    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_padding": 6, "receipt_tolerance": "3" }),
    )
    .await
    .assert_redirect();
    let alpha = Company::query()
        .filter(Company::id.eq(s.alpha.id))
        .first_or_fail()
        .await?;
    assert_eq!((alpha.receipt_tolerance, alpha.sku_padding), (decimal("3"), 6));

    Ok(())
}
