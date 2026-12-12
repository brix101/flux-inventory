//! Sprint 15 slice 4, edge cases (tester): odd texts and types for the over-receipt tolerance,
//! super admins, a deny override, history only for real changes, the tolerance staying on its
//! own page, and the rest of Settings → Company saving as before.

use crate::support::{entries, manager_of, member_in, page_history};
use app::access::{self, Permission};
use app::audit;
use app::models::{AuditLog, Company, DocumentNumberFormat, PermissionOverride, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const MESSAGE: &str = "Enter a percentage from 0 to 100, with up to 2 decimals.";
const FIELD: &str = "Over-receipt tolerance (%)";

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

async fn fresh(company: &Company) -> laravel::Result<Company> {
    Company::query()
        .filter(Company::id.eq(company.id))
        .first_or_fail()
        .await
}

async fn tolerance(company: &Company) -> laravel::Result<Decimal> {
    Ok(fresh(company).await?.receipt_tolerance)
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

async fn deny(company: &Company, user: &User, permission: Permission) -> laravel::Result<()> {
    audit::transaction(async || {
        create!(PermissionOverride {
            company_id: company.id,
            user_id: user.id,
            permission: permission.name(),
            granted: false,
        })
        .await
        .map(|_| ())
    })
    .await
}

async fn alpha_manager() -> laravel::Result<(Company, Company, User)> {
    let s = crate::support::two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@tol-edges.test").await?;
    Ok((s.alpha, s.beta, ana))
}

// ---------------------------------------------------------------------------------------------
// Texts and types
// ---------------------------------------------------------------------------------------------

/// Texts the `decimal` rule accepts as written are stored as the number they spell.
#[laravel::test]
async fn odd_but_valid_texts_are_stored_exactly(app: Application) -> laravel::Result<()> {
    let (alpha, _, ana) = alpha_manager().await?;

    for (sent, stored) in [
        ("002.50", "2.5"),
        ("2.", "2"),
        (".5", "0.5"),
        (" 3 ", "3"),
        ("100.00", "100"),
        ("0.01", "0.01"),
        ("99.99", "99.99"),
        ("0100", "100"),
        ("+4", "4"),
        ("0.00", "0"),
        ("\t7.25\n", "7.25"),
        // TrimStrings drops NUL at either end (CLAUDE.md); inside the text it is refused.
        ("8\u{0}", "8"),
    ] {
        let response = save(&app, &ana, "alpha", json!({ "receipt_tolerance": sent })).await;
        assert!(
            response.status().is_redirection(),
            "{sent:?} should be accepted: {}",
            response.text()
        );
        assert_eq!(tolerance(&alpha).await?, decimal(stored), "{sent:?}");
    }

    Ok(())
}

#[laravel::test]
async fn odd_texts_are_refused_with_the_one_message(app: Application) -> laravel::Result<()> {
    let (alpha, _, ana) = alpha_manager().await?;
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2" }))
        .await
        .assert_redirect();
    let before = entries("company", alpha.id).await?.len();

    let long_nines = "9".repeat(10_000);
    let one_and_zeros = format!("1{}", "0".repeat(1_000));
    let many_decimals = format!("0.{}1", "0".repeat(1_000));
    for bad in [
        "2,5",
        "100.001",
        "0.001",
        "2.000",
        "100.01",
        "-0.01",
        "-1",
        " ",
        ".",
        "+",
        "-",
        "1 0",
        "1_0",
        "0x10",
        "NaN",
        "inf",
        "Infinity",
        "1e1",
        "1E-1",
        "\u{0662}",          // Arabic-Indic two
        "\u{FF12}",          // fullwidth two
        "\u{0968}.\u{0966}", // Devanagari two point zero
        "2\u{0}5",
        "2%",
        "١٠٠",
        long_nines.as_str(),
        one_and_zeros.as_str(),
        many_decimals.as_str(),
    ] {
        let response = save(&app, &ana, "alpha", json!({ "receipt_tolerance": bad })).await;
        assert_eq!(response.status(), 422, "{bad:?}: {}", response.text());
        assert_eq!(
            response.json()["errors"]["receipt_tolerance"],
            json!([MESSAGE]),
            "{bad:?}"
        );
    }

    assert_eq!(tolerance(&alpha).await?, decimal("2"));
    assert_eq!(entries("company", alpha.id).await?.len(), before, "nothing logged");

    Ok(())
}

/// Leading zeros don't count as digits: a long run of them before a valid value is either read as
/// that value or refused on the field, never a server error.
#[laravel::test]
async fn a_long_run_of_leading_zeros_never_fails_the_server(app: Application) -> laravel::Result<()> {
    let (alpha, _, ana) = alpha_manager().await?;

    let text = format!("{}2.5", "0".repeat(5_000));
    let response = save(&app, &ana, "alpha", json!({ "receipt_tolerance": text })).await;
    match response.status().as_u16() {
        302 | 303 => assert_eq!(tolerance(&alpha).await?, decimal("2.5")),
        422 => {
            assert_eq!(response.json()["errors"]["receipt_tolerance"], json!([MESSAGE]));
            assert_eq!(tolerance(&alpha).await?, decimal("0"));
        }
        status => panic!("unexpected {status}: {}", response.text()),
    }

    Ok(())
}

#[laravel::test]
async fn odd_json_types_are_refused_on_the_field(app: Application) -> laravel::Result<()> {
    let (alpha, _, ana) = alpha_manager().await?;

    for bad in [
        json!(1.234),
        json!(100.001),
        json!(100.01),
        json!(1e300),
        json!(-0.5),
        json!(i64::MAX),
        json!(u64::MAX),
        json!(false),
        json!({ "value": "2" }),
        json!(["2"]),
    ] {
        let response = save(&app, &ana, "alpha", json!({ "receipt_tolerance": bad })).await;
        assert_eq!(response.status(), 422, "{bad}: {}", response.text());
        assert_eq!(
            response.json()["errors"]["receipt_tolerance"],
            json!([MESSAGE]),
            "{bad}"
        );
    }
    assert_eq!(tolerance(&alpha).await?, decimal("0"));

    // Whole JSON numbers inside the range are fine.
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": 100 }))
        .await
        .assert_redirect();
    assert_eq!(tolerance(&alpha).await?, decimal("100"));
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": 0 }))
        .await
        .assert_redirect();
    assert_eq!(tolerance(&alpha).await?, decimal("0"));

    Ok(())
}

/// A browser save sends the blank field as `null` (Edit.tsx); a plain form post sends "". Both are
/// refused and go back with the error; leaving the field out keeps the value.
#[laravel::test]
async fn browser_saves_blank_refused_absent_kept(app: Application) -> laravel::Result<()> {
    let (alpha, _, ana) = alpha_manager().await?;
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2" }))
        .await
        .assert_redirect();

    for blank in ["", "   ", "\u{0}"] {
        app.put("/alpha/settings/company")
            .acting_as(&ana)
            .from("/alpha/settings/company")
            .form([
                ("sku_prefix", "P{yy}"),
                ("sku_padding", "5"),
                ("receipt_tolerance", blank),
            ])
            .await
            .assert_redirect_back_with_errors(&["receipt_tolerance"]);
    }
    assert_eq!(tolerance(&alpha).await?, decimal("2"));

    app.put("/alpha/settings/company")
        .acting_as(&ana)
        .from("/alpha/settings/company")
        .form([("sku_prefix", "P{yy}"), ("sku_padding", "6")])
        .await
        .assert_redirect();
    let alpha = fresh(&alpha).await?;
    assert_eq!((alpha.receipt_tolerance, alpha.sku_padding), (decimal("2"), 6));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Who may save it
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_super_admin_saves_it_in_any_company(app: Application) -> laravel::Result<()> {
    let (alpha, beta, _) = alpha_manager().await?;
    let admin =
        create!(User::factory() { name: "Sam Super", email: "sam@tol-edges.test", is_super_admin: true }).await?;

    let response = app.get("/beta/settings/company").acting_as(&admin).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("receiving.receiptTolerance"), Some(&json!("0.00")));

    save(&app, &admin, "beta", json!({ "receipt_tolerance": "12.5" }))
        .await
        .assert_redirect();
    assert_eq!(tolerance(&beta).await?, decimal("12.5"));
    assert_eq!(tolerance(&alpha).await?, decimal("0"));

    let log = entries("company", beta.id).await?.pop().expect("an entry");
    assert_eq!(log.user_name, "Sam Super");
    assert_eq!(lines(&log), vec![line(FIELD, "0.00", "12.50")]);

    Ok(())
}

#[laravel::test]
async fn a_deny_override_on_settings_edit_refuses_the_save(app: Application) -> laravel::Result<()> {
    let (alpha, _, _) = alpha_manager().await?;
    let olga = manager_of(&alpha, "Olga Over", "olga@tol-edges.test").await?;
    deny(&alpha, &olga, Permission::SettingsEdit).await?;
    let before = entries("company", alpha.id).await?.len();

    // She still reads the page (settings:view stays) but can't save it.
    let response = app.get("/alpha/settings/company").acting_as(&olga).await;
    response.assert_ok();
    save(&app, &olga, "alpha", json!({ "receipt_tolerance": "5" }))
        .await
        .assert_forbidden();
    // Refused before the form is read: a bad value gets 403, not its field error.
    let other = manager_of(&alpha, "Otto Over", "otto@tol-edges.test").await?;
    deny(&alpha, &other, Permission::SettingsEdit).await?;
    save(&app, &other, "alpha", json!({ "receipt_tolerance": "abc" }))
        .await
        .assert_forbidden();

    assert_eq!(tolerance(&alpha).await?, decimal("0"));
    assert_eq!(entries("company", alpha.id).await?.len(), before);

    Ok(())
}

#[laravel::test]
async fn a_deny_override_on_settings_view_hides_the_page(app: Application) -> laravel::Result<()> {
    let (alpha, _, _) = alpha_manager().await?;
    let vera = manager_of(&alpha, "Vera View", "vera@tol-edges.test").await?;
    deny(&alpha, &vera, Permission::SettingsView).await?;

    app.get("/alpha/settings/company")
        .acting_as(&vera)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn a_member_without_settings_access_can_neither_see_nor_save(app: Application) -> laravel::Result<()> {
    let (alpha, _, _) = alpha_manager().await?;
    let carl = member_in(
        &alpha,
        "Carl Clerk",
        "carl@tol-edges.test",
        &["sales_all", "inventory_user"],
    )
    .await?;

    app.get("/alpha/settings/company")
        .acting_as(&carl)
        .await
        .assert_forbidden();
    save(&app, &carl, "alpha", json!({ "receipt_tolerance": "5" }))
        .await
        .assert_forbidden();
    assert_eq!(tolerance(&alpha).await?, decimal("0"));

    Ok(())
}

#[laravel::test]
async fn a_guest_cannot_save(app: Application) -> laravel::Result<()> {
    let (alpha, _, _) = alpha_manager().await?;

    let response = app
        .put("/alpha/settings/company")
        .json(json!({ "sku_prefix": "P{yy}", "sku_padding": 5, "receipt_tolerance": "5" }))
        .await;
    assert!(
        [401, 302, 303, 403].contains(&response.status().as_u16()),
        "guest got {}",
        response.status()
    );
    assert_eq!(tolerance(&alpha).await?, decimal("0"));

    Ok(())
}

#[laravel::test]
async fn a_non_member_super_admin_flag_off_cannot_save_other_companies(app: Application) -> laravel::Result<()> {
    let (_, beta, ana) = alpha_manager().await?;

    // Ana manages Alpha only; Beta's page and save are out of reach (404 or 403, never a save).
    let response = app.get("/beta/settings/company").acting_as(&ana).await;
    assert!(
        [403, 404].contains(&response.status().as_u16()),
        "{}",
        response.status()
    );
    let response = save(&app, &ana, "beta", json!({ "receipt_tolerance": "5" })).await;
    assert!(
        [403, 404].contains(&response.status().as_u16()),
        "{}",
        response.status()
    );
    assert_eq!(tolerance(&beta).await?, decimal("0"));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn only_a_real_change_is_logged(app: Application) -> laravel::Result<()> {
    let (alpha, _, ana) = alpha_manager().await?;
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2.5" }))
        .await
        .assert_redirect();
    let before = entries("company", alpha.id).await?.len();

    // The same number written differently, and a save that changes nothing at all.
    for same in [json!("2.50"), json!("002.5"), json!(" 2.5 "), json!(2.5), json!("+2.5")] {
        save(&app, &ana, "alpha", json!({ "receipt_tolerance": same }))
            .await
            .assert_redirect();
    }
    assert_eq!(
        entries("company", alpha.id).await?.len(),
        before,
        "no entry for an unchanged value"
    );

    // A save of another card logs only that card.
    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_padding": 6, "receipt_tolerance": "2.50" }),
    )
    .await
    .assert_redirect();
    let logs = entries("company", alpha.id).await?;
    assert_eq!(logs.len(), before + 1);
    assert_eq!(lines(logs.last().unwrap()), vec![line("SKU digits", "5", "6")]);

    Ok(())
}

#[laravel::test]
async fn the_edges_of_the_range_read_with_two_decimals(app: Application) -> laravel::Result<()> {
    let (alpha, _, ana) = alpha_manager().await?;

    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "100" }))
        .await
        .assert_redirect();
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "0" }))
        .await
        .assert_redirect();
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "0.01" }))
        .await
        .assert_redirect();

    let logs = entries("company", alpha.id).await?;
    let saved: Vec<_> = logs.iter().rev().take(3).rev().flat_map(lines).collect();
    assert_eq!(
        saved,
        vec![
            line(FIELD, "0.00", "100.00"),
            line(FIELD, "100.00", "0.00"),
            line(FIELD, "0.00", "0.01"),
        ]
    );
    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("receiving.receiptTolerance"), Some(&json!("0.01")));

    Ok(())
}

/// A save whose other card is refused under the lock (a document number pattern another
/// company's would read alike is checked by `save_document_numbers`, but a next number below one
/// is a field rule) keeps the tolerance unsaved and logs nothing.
#[laravel::test]
async fn a_refused_save_keeps_the_tolerance_and_logs_nothing(app: Application) -> laravel::Result<()> {
    let (alpha, _, ana) = alpha_manager().await?;
    let before = entries("company", alpha.id).await?.len();

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({ "receipt_tolerance": "3", "document_numbers": { "PO": { "next_number": 0 } } }),
    )
    .await;
    response.assert_invalid(&["document_numbers.PO.next_number"]);

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({ "receipt_tolerance": "3", "sku_prefix": "" }),
    )
    .await;
    response.assert_invalid(&["sku_prefix"]);

    assert_eq!(tolerance(&alpha).await?, decimal("0"));
    assert_eq!(entries("company", alpha.id).await?.len(), before);

    Ok(())
}

#[laravel::test]
async fn every_field_error_comes_back_with_the_tolerance(app: Application) -> laravel::Result<()> {
    let (_, _, ana) = alpha_manager().await?;

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({
            "sku_padding": 0,
            "next_sku_number": 0,
            "receipt_tolerance": "101",
            "document_numbers": { "PO": { "padding": 11 } },
        }),
    )
    .await;
    response.assert_invalid(&[
        "sku_padding",
        "next_sku_number",
        "receipt_tolerance",
        "document_numbers.PO.padding",
    ]);

    Ok(())
}

/// The History aside shows the tolerance entry to anyone who may open the page, read-only ones too.
#[laravel::test]
async fn the_history_aside_shows_the_tolerance_line(app: Application) -> laravel::Result<()> {
    let (_, _, ana) = alpha_manager().await?;
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2" }))
        .await
        .assert_redirect();

    let history = page_history(&app, &ana, "/alpha/settings/company".to_owned()).await;
    let entry = history.first().expect("the newest entry first");
    let text = entry.to_string();
    assert!(text.contains(FIELD), "{text}");
    assert!(text.contains("0.00") && text.contains("2.00"), "{text}");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Where the tolerance shows
// ---------------------------------------------------------------------------------------------

/// The Receiving card's prop is on Settings → Company only, and never in the shared props. (The
/// whole `Company` model, tolerance included, is still each page's `company` prop, like the SKU
/// pattern: see the tester's report.)
#[laravel::test]
async fn the_receiving_prop_is_only_on_the_settings_page(app: Application) -> laravel::Result<()> {
    let (_, _, ana) = alpha_manager().await?;
    save(&app, &ana, "alpha", json!({ "receipt_tolerance": "2" }))
        .await
        .assert_redirect();

    for url in [
        "/alpha/dashboard",
        "/alpha/products",
        "/alpha/purchase-orders",
        "/alpha/settings/users",
        "/alpha/settings/audit",
    ] {
        let response = app.get(url).acting_as(&ana).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(page.prop("receiving"), None, "{url}");
        let companies = page.prop("companies").cloned().unwrap_or(Value::Null);
        assert!(
            !companies.to_string().contains("receipt_tolerance") && !companies.to_string().contains("receiptTolerance"),
            "{url}: shared companies carry the tolerance"
        );
    }

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The rest of the page saves as before
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn document_numbers_and_products_save_as_before(app: Application) -> laravel::Result<()> {
    let (alpha, _, ana) = alpha_manager().await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({
            "sku_prefix": "SKU-",
            "sku_padding": 4,
            "next_sku_number": 42,
            "document_numbers": { "PO": { "prefix": "PUR{yy}", "padding": 4, "next_number": 7 } },
        }),
    )
    .await
    .assert_redirect();

    let saved = fresh(&alpha).await?;
    assert_eq!((saved.sku_prefix.as_str(), saved.sku_padding), ("SKU-", 4));
    assert_eq!(saved.receipt_tolerance, decimal("0"), "left out, so unchanged");
    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("products.nextSkuNumber"), Some(&json!(42)));
    let po = page
        .prop("documentNumbers")
        .and_then(Value::as_array)
        .and_then(|rows| rows.iter().find(|row| row["code"] == "PO"))
        .cloned()
        .expect("the PO row");
    assert_eq!(po["prefix"], json!("PUR{yy}"));
    assert_eq!(po["padding"], json!(4));
    assert_eq!(po["nextNumber"], json!(7));
    assert_eq!(page.prop("receiving.receiptTolerance"), Some(&json!("0.00")));

    // And with the tolerance in the same save, all three cards land together.
    save(
        &app,
        &ana,
        "alpha",
        json!({
            "sku_prefix": "SKU-",
            "sku_padding": 5,
            "document_numbers": { "PO": { "padding": 5 } },
            "receipt_tolerance": "1.5",
        }),
    )
    .await
    .assert_redirect();
    let saved = fresh(&alpha).await?;
    assert_eq!((saved.sku_padding, saved.receipt_tolerance), (5, decimal("1.5")));
    let numbering = DocumentNumberFormat::query()
        .filter(DocumentNumberFormat::company_id.eq(alpha.id) & DocumentNumberFormat::code.eq("PO"))
        .first_or_fail()
        .await?;
    assert_eq!(numbering.padding, 5);

    Ok(())
}

/// Seeding a new company (or a company row created without the field) gives 0, and creating a
/// company logs no tolerance line.
#[laravel::test]
async fn a_new_company_starts_at_zero_without_a_tolerance_line(_app: Application) -> laravel::Result<()> {
    let delta = audit::transaction(async || {
        let company = create!(Company::factory() { name: "Delta", code: "delta" }).await?;
        access::create_default_groups(&company).await?;
        Ok(company)
    })
    .await?;
    assert_eq!(delta.receipt_tolerance, decimal("0"));
    let created = entries("company", delta.id).await?;
    assert!(
        created.iter().flat_map(lines).all(|(field, _, _)| field != FIELD),
        "no tolerance line on create"
    );

    Ok(())
}
