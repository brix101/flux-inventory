//! Edges of this company's contact settings and Hide here (Sprint 9, slice 3), found by the
//! tester: fields a user may not edit, roles that come and go, hidden and archived contacts,
//! odd day values, tampered bodies, history wording, and Beta's notes never reaching Alpha.

use crate::support::{
    contact_edit_form, contact_manager_of, customer, customer_and_supplier, entries, member_in, page_history,
    set_terms, supplier, two_companies,
};
use app::access;
use app::export::Cell;
use app::http::handlers::partner_exports;
use app::http::handlers::settings::audit_exports;
use app::http::handlers::settings::audit_logs::{AuditFilters, Visible};
use app::models::{Company, CompanyPartner, Partner, User};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn settings_url(company: &Company, partner: &Partner) -> String {
    format!("/{}/contacts/{}/settings", company.code, partner.id)
}

fn hide_url(company: &Company, partner: &Partner) -> String {
    format!("/{}/contacts/{}/company-archive", company.code, partner.id)
}

fn archive_url(company: &Company, partner: &Partner) -> String {
    format!("/{}/contacts/{}/archive", company.code, partner.id)
}

fn page_url(company: &Company, partner: &Partner) -> String {
    format!("/{}/contacts/{}", company.code, partner.id)
}

async fn row(company: &Company, partner: &Partner) -> laravel::Result<Option<CompanyPartner>> {
    CompanyPartner::for_company(company.id, partner.id).await
}

async fn days(company: &Company, partner: &Partner) -> laravel::Result<(Option<i32>, Option<i32>)> {
    Ok(row(company, partner).await?.map_or((None, None), |row| {
        (row.customer_payment_days, row.supplier_payment_days)
    }))
}

/// Every settings entry of the contact, in any company, oldest first.
async fn settings_entries(partner: &Partner) -> laravel::Result<usize> {
    Ok(app::models::AuditLog::query()
        .filter(
            app::models::AuditLog::record_type.eq(CompanyPartner::RECORD_TYPE)
                & app::models::AuditLog::subject_id.eq(partner.id),
        )
        .count()
        .await? as usize)
}

/// Edits customer and supplier terms (Sales and Purchase users).
async fn terms_editor(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    member_in(company, name, email, &["sales_own", "purchase_user"]).await
}

/// Edits terms and hides customers and suppliers (Sales and Purchase managers).
async fn hider(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    member_in(company, name, email, &["sales_manager", "purchase_manager"]).await
}

async fn list_names(app: &Application, user: &User, url: &str) -> Vec<String> {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    page.prop("partners.data")
        .and_then(Value::as_array)
        .expect("rows")
        .iter()
        .filter_map(|row| row["name"].as_str().map(str::to_owned))
        .collect()
}

// --- Fields the user may not edit -------------------------------------------------------------

#[laravel::test]
async fn customers_edit_alone_never_changes_supplier_terms_even_when_sent(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    set_terms(&s.alpha, &apex, Some(30), Some(45)).await?;
    // customers:edit, and suppliers:view through Purchase: Viewer-like access is not needed:
    // the contact is a customer, so customers:view opens it.
    let sales = member_in(&s.alpha, "Sal Sales", "sal@sales.test", &["sales_own"]).await?;

    for supplier_days in [json!(10), Value::Null, json!("")] {
        app.put(settings_url(&s.alpha, &apex))
            .acting_as(&sales)
            .json(json!({
                "customer_payment_days": 30,
                "supplier_payment_days": supplier_days,
                "notes": null,
            }))
            .await
            .assert_redirect();
        assert_eq!(days(&s.alpha, &apex).await?, (Some(30), Some(45)), "{supplier_days}");
    }

    // Only the field they may edit, with a form body.
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&sales)
        .from(&page_url(&s.alpha, &apex))
        .form([
            ("customer_payment_days", "7"),
            ("supplier_payment_days", ""),
            ("notes", ""),
        ])
        .await
        .assert_redirect_to(page_url(&s.alpha, &apex));
    assert_eq!(days(&s.alpha, &apex).await?, (Some(7), Some(45)));

    Ok(())
}

#[laravel::test]
async fn suppliers_edit_alone_may_save_notes_on_a_customer_only_contact(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    // suppliers:edit, plus customers:view (Inventory User doesn't have it; Sales: Viewer-like
    // access comes from the viewer group).
    let buyer = member_in(&s.alpha, "Bob Buyer", "bob@buyer.test", &["purchase_user", "viewer"]).await?;

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&buyer)
        .json(json!({ "customer_payment_days": 15, "notes": "Front desk only." }))
        .await
        .assert_redirect();

    let saved = row(&s.alpha, &acme).await?.expect("a row");
    assert_eq!(
        saved.customer_payment_days, None,
        "customers:edit is needed for customer terms"
    );
    assert_eq!(saved.notes.as_deref(), Some("Front desk only."));

    Ok(())
}

#[laravel::test]
async fn absent_fields_keep_their_values(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;
    set_terms(&s.alpha, &apex, Some(30), Some(45)).await?;

    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(json!({ "notes": "Only the notes." }))
        .await
        .assert_redirect();
    let saved = row(&s.alpha, &apex).await?.expect("a row");
    assert_eq!(
        (saved.customer_payment_days, saved.supplier_payment_days),
        (Some(30), Some(45))
    );
    assert_eq!(saved.notes.as_deref(), Some("Only the notes."));

    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(json!({ "supplier_payment_days": 60 }))
        .await
        .assert_redirect();
    let saved = row(&s.alpha, &apex).await?.expect("a row");
    assert_eq!(
        (saved.customer_payment_days, saved.supplier_payment_days),
        (Some(30), Some(60))
    );
    assert_eq!(saved.notes.as_deref(), Some("Only the notes."));

    Ok(())
}

#[laravel::test]
async fn tampered_active_company_and_contact_fields_are_ignored(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let other = customer(&s.alpha, "Other Co").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(json!({
            "customer_payment_days": 20,
            "notes": "Hi",
            "active": false,
            "company_id": s.beta.id,
            "partner_id": other.id,
            "id": 1,
        }))
        .await
        .assert_redirect();

    let saved = row(&s.alpha, &acme).await?.expect("Alpha's row");
    assert!(saved.active, "settings never hide");
    assert_eq!(saved.customer_payment_days, Some(20));
    assert!(row(&s.beta, &acme).await?.is_none());
    assert!(row(&s.alpha, &other).await?.is_none());

    Ok(())
}

// --- Roles that change ------------------------------------------------------------------------

#[laravel::test]
async fn terms_of_a_role_the_contact_lost_are_kept_but_never_changed(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    set_terms(&s.alpha, &apex, Some(30), Some(45)).await?;
    let manager = contact_manager_of(&s.alpha, "Mo Manager", "mo@manager.test").await?;

    // Apex stops being a customer.
    app.put(page_url(&s.alpha, &apex))
        .acting_as(&manager)
        .json(contact_edit_form(&apex, json!({ "is_customer": false })))
        .await
        .assert_redirect();
    assert!(!Partner::find_or_fail(apex.id).await?.is_customer);

    // Sending customer terms now changes nothing, not even clearing them.
    for customer_days in [json!(10), json!("")] {
        app.put(settings_url(&s.alpha, &apex))
            .acting_as(&manager)
            .json(json!({ "customer_payment_days": customer_days, "supplier_payment_days": 45 }))
            .await
            .assert_redirect();
        assert_eq!(days(&s.alpha, &apex).await?, (Some(30), Some(45)));
    }

    // The stored customer terms are kept but hidden: not on the page, not in the export.
    let page = app
        .get(page_url(&s.alpha, &apex))
        .acting_as(&manager)
        .await
        .assert_ok()
        .assert_inertia();
    page.equals("settings.customerPaymentDays", Value::Null)
        .equals("settings.supplierPaymentDays", 45)
        .equals("partner.isCustomer", false);
    let apex_terms = async || -> laravel::Result<Vec<Cell>> {
        let sheet =
            partner_exports::sheet(&manager, &s.alpha, &serde_json::from_value(json!({})).expect("filters")).await?;
        let row = sheet
            .rows
            .into_iter()
            .find(|row| matches!(&row[0], Cell::Text(name) if name == "Apex Steel"))
            .expect("Apex in Alpha's export");
        Ok(row[8..10].to_vec())
    };
    assert_eq!(apex_terms().await?, [Cell::Empty, Cell::Count(45)]);

    // A customer again: the stored 30 shows again.
    let apex = Partner::find_or_fail(apex.id).await?;
    app.put(page_url(&s.alpha, &apex))
        .acting_as(&manager)
        .json(contact_edit_form(&apex, json!({ "is_customer": true })))
        .await
        .assert_redirect();
    assert_eq!(days(&s.alpha, &apex).await?, (Some(30), Some(45)));
    app.get(page_url(&s.alpha, &apex))
        .acting_as(&manager)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("settings.customerPaymentDays", 30)
        .equals("settings.supplierPaymentDays", 45);
    assert_eq!(apex_terms().await?, [Cell::Count(30), Cell::Count(45)]);

    Ok(())
}

// --- Hidden and archived contacts -------------------------------------------------------------

#[laravel::test]
async fn a_hidden_contacts_settings_still_save_and_it_stays_hidden(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = hider(&s.alpha, "Ada Hider", "ada@hider.test").await?;

    app.post(hide_url(&s.alpha, &acme))
        .acting_as(&ada)
        .await
        .assert_redirect();
    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(json!({ "customer_payment_days": 14, "notes": "Paused." }))
        .await
        .assert_redirect();

    let saved = row(&s.alpha, &acme).await?.expect("a row");
    assert!(!saved.active);
    assert_eq!(saved.customer_payment_days, Some(14));
    assert_eq!(saved.notes.as_deref(), Some("Paused."));
    let events: Vec<String> = entries(CompanyPartner::RECORD_TYPE, saved.id)
        .await?
        .into_iter()
        .map(|log| log.event)
        .collect();
    assert_eq!(events, ["partner.hidden", "updated"]);

    Ok(())
}

#[laravel::test]
async fn an_archived_contact_can_be_hidden_and_shown_here(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let manager = contact_manager_of(&s.alpha, "Mo Manager", "mo@manager.test").await?;

    app.post(archive_url(&s.alpha, &acme))
        .acting_as(&manager)
        .await
        .assert_redirect();
    app.post(hide_url(&s.alpha, &acme))
        .acting_as(&manager)
        .await
        .assert_redirect();
    assert!(!row(&s.alpha, &acme).await?.expect("a row").active);
    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&manager)
        .json(json!({ "customer_payment_days": 5 }))
        .await
        .assert_redirect();
    app.delete(hide_url(&s.alpha, &acme))
        .acting_as(&manager)
        .await
        .assert_redirect();
    let saved = row(&s.alpha, &acme).await?.expect("a row");
    assert!(saved.active);
    assert_eq!(saved.customer_payment_days, Some(5));
    assert!(!Partner::find_or_fail(acme.id).await?.active, "still archived");

    Ok(())
}

#[laravel::test]
async fn hidden_in_beta_then_archived_and_restored_is_still_hidden_in_beta(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let alpha_manager = contact_manager_of(&s.alpha, "Mo Manager", "mo@manager.test").await?;
    let beta_manager = contact_manager_of(&s.beta, "Bo Manager", "bo@manager.test").await?;

    app.post(hide_url(&s.beta, &acme))
        .acting_as(&beta_manager)
        .await
        .assert_redirect();
    app.post(archive_url(&s.alpha, &acme))
        .acting_as(&alpha_manager)
        .await
        .assert_redirect();
    app.delete(archive_url(&s.alpha, &acme))
        .acting_as(&alpha_manager)
        .await
        .assert_redirect();

    assert!(Partner::find_or_fail(acme.id).await?.active);
    assert!(!row(&s.beta, &acme).await?.expect("Beta's row").active);
    assert!(row(&s.alpha, &acme).await?.is_none());

    assert_eq!(
        list_names(&app, &alpha_manager, "/alpha/contacts").await,
        ["Acme Trading"]
    );
    assert!(list_names(&app, &beta_manager, "/beta/contacts").await.is_empty());
    assert_eq!(
        list_names(&app, &beta_manager, "/beta/contacts?status=hidden").await,
        ["Acme Trading"]
    );
    assert!(
        list_names(&app, &alpha_manager, "/alpha/contacts?status=hidden")
            .await
            .is_empty()
    );

    Ok(())
}

// --- Odd values -------------------------------------------------------------------------------

#[laravel::test]
async fn odd_day_values_are_refused_or_read_plainly_never_a_server_error(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    for bad in [
        json!(99_999_999_999_i64),
        json!(2_147_483_648_i64),
        json!(-2_147_483_649_i64),
        json!("99999999999999999999"),
        json!(true),
        json!([30]),
        json!({ "days": 30 }),
        json!("30 days"),
        json!("３０"),
        json!("1e2"),
        json!("30."),
    ] {
        let response = app
            .put(settings_url(&s.alpha, &apex))
            .acting_as(&ada)
            .json(json!({ "customer_payment_days": bad.clone(), "supplier_payment_days": bad.clone() }))
            .await;
        assert_eq!(response.status().as_u16(), 422, "{bad}");
    }
    assert!(row(&s.alpha, &apex).await?.is_none(), "nothing saved");

    // Leading zeros and negative zero read as the number.
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(json!({ "customer_payment_days": "00030", "supplier_payment_days": -0 }))
        .await
        .assert_redirect();
    // -0 is 0, due at once, stored as empty.
    assert_eq!(days(&s.alpha, &apex).await?, (Some(30), None));

    // A form body with surrounding spaces is trimmed first.
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .from(&page_url(&s.alpha, &apex))
        .form([("customer_payment_days", " 45 "), ("supplier_payment_days", "365")])
        .await
        .assert_redirect_to(page_url(&s.alpha, &apex));
    assert_eq!(days(&s.alpha, &apex).await?, (Some(45), Some(365)));

    Ok(())
}

#[laravel::test]
async fn notes_keep_markup_as_text_and_lose_only_outer_spaces(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;
    let markup = "<script>alert('x')</script> & <b>bold</b>\n\"quoted\" 'single' ✓ 日本";

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(json!({ "notes": format!("  {markup}  ") }))
        .await
        .assert_redirect();
    assert_eq!(
        row(&s.alpha, &acme).await?.and_then(|row| row.notes).as_deref(),
        Some(markup)
    );
    let page = app
        .get(page_url(&s.alpha, &acme))
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_inertia();
    page.equals("settings.notes", markup);

    // Only spaces: cleared, like empty.
    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(json!({ "notes": "   \n  " }))
        .await
        .assert_redirect();
    assert_eq!(row(&s.alpha, &acme).await?.and_then(|row| row.notes), None);

    Ok(())
}

#[laravel::test]
async fn only_spaces_on_a_contact_without_settings_creates_no_row(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(json!({ "customer_payment_days": "", "notes": "   " }))
        .await
        .assert_redirect();
    assert!(row(&s.alpha, &acme).await?.is_none());
    assert_eq!(settings_entries(&acme).await?, 0);

    Ok(())
}

#[laravel::test]
async fn notes_count_characters_not_bytes(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(json!({ "notes": "日".repeat(2000) }))
        .await
        .assert_redirect();
    assert_eq!(
        row(&s.alpha, &acme)
            .await?
            .and_then(|row| row.notes)
            .map(|notes| notes.chars().count()),
        Some(2000)
    );
    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(json!({ "notes": 42 }))
        .await
        .assert_invalid(&["notes"]);

    Ok(())
}

#[laravel::test]
async fn a_refused_save_changes_nothing_and_writes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(json!({ "customer_payment_days": 30, "notes": "First." }))
        .await
        .assert_redirect();
    let logged = settings_entries(&apex).await?;

    // One bad field fails the whole save: the good notes and supplier terms aren't kept either.
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(json!({ "customer_payment_days": 400, "supplier_payment_days": 10, "notes": "Second." }))
        .await
        .assert_invalid(&["customer_payment_days"]);
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(json!({ "customer_payment_days": 10, "supplier_payment_days": 10, "notes": "x".repeat(2001) }))
        .await
        .assert_invalid(&["notes"]);

    let saved = row(&s.alpha, &apex).await?.expect("a row");
    assert_eq!(
        (saved.customer_payment_days, saved.supplier_payment_days),
        (Some(30), None)
    );
    assert_eq!(saved.notes.as_deref(), Some("First."));
    assert_eq!(settings_entries(&apex).await?, logged);

    Ok(())
}

// --- History --------------------------------------------------------------------------------

#[laravel::test]
async fn one_save_is_one_entry_worded_in_days(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let ada = member_in(
        &s.alpha,
        "Ada Admin",
        "ada@admin.test",
        &["sales_manager", "purchase_manager", access::ADMINISTRATOR],
    )
    .await?;

    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(json!({ "customer_payment_days": 0, "supplier_payment_days": 30, "notes": "Net 30" }))
        .await
        .assert_redirect();
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(json!({ "customer_payment_days": 1, "supplier_payment_days": 30, "notes": "Net 30" }))
        .await
        .assert_redirect();
    app.post(hide_url(&s.alpha, &apex))
        .acting_as(&ada)
        .await
        .assert_redirect();
    app.delete(hide_url(&s.alpha, &apex))
        .acting_as(&ada)
        .await
        .assert_redirect();

    let history: Vec<Value> = page_history(&app, &ada, page_url(&s.alpha, &apex))
        .await
        .into_iter()
        .filter(|entry| entry["recordType"] == "partner_settings")
        .collect();
    assert_eq!(history.len(), 4, "{history:?}");
    let change = |entry: &Value, field: &str| -> Option<(Value, Value)> {
        entry["changes"]
            .as_array()?
            .iter()
            .find(|change| change["field"] == field)
            .map(|change| (change["old"].clone(), change["new"].clone()))
    };
    let first = history
        .iter()
        .find(|entry| change(entry, "Notes").is_some())
        .expect("the first save");
    // 0 days is stored as empty (due at once), the default, so the first save leaves it out.
    assert_eq!(first["changes"].as_array().map(Vec::len), Some(2), "{first}");
    assert_eq!(change(first, "Customer payment terms"), None);
    assert_eq!(
        change(first, "Supplier payment terms"),
        Some((Value::Null, json!("30 days")))
    );
    assert_eq!(change(first, "Notes"), Some((Value::Null, json!("Net 30"))));
    let second = history
        .iter()
        .find(|entry| change(entry, "Customer payment terms").is_some() && change(entry, "Notes").is_none())
        .expect("the second save");
    assert_eq!(
        change(second, "Customer payment terms"),
        Some((json!("Due at once"), json!("1 day")))
    );
    let mut events: Vec<&str> = history.iter().filter_map(|entry| entry["event"].as_str()).collect();
    events.sort_unstable();
    // The first save reads as a change (`CREATED_AS_CHANGE`).
    assert_eq!(events, ["partner.hidden", "partner.shown", "updated", "updated"]);

    // The Audit log lists the same four, labelled as contact settings of Apex.
    let page = app
        .get("/alpha/settings/audit?record_type=partner_settings")
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_inertia();
    let rows = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows");
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(rows.iter().all(|row| row["recordLabel"] == "Apex Steel"), "{rows:?}");

    Ok(())
}

#[laravel::test]
async fn betas_notes_never_reach_alpha_anywhere(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let secret = "Beta pays late, keep it quiet";
    let bea = hider(&s.beta, "Bea Hider", "bea@hider.test").await?;
    let ada = member_in(
        &s.alpha,
        "Ada Admin",
        "ada@admin.test",
        &["sales_manager", "purchase_manager", access::ADMINISTRATOR],
    )
    .await?;

    app.put(settings_url(&s.beta, &apex))
        .acting_as(&bea)
        .json(json!({ "customer_payment_days": 77, "notes": secret }))
        .await
        .assert_redirect();
    app.post(hide_url(&s.beta, &apex))
        .acting_as(&bea)
        .await
        .assert_redirect();

    // The page as HTML (its props), its deferred history, the Audit log and both exports.
    let html = app.get(page_url(&s.alpha, &apex)).acting_as(&ada).await.text();
    assert!(html.contains("Apex Steel"));
    assert!(!html.contains("pays late"), "Beta's notes on Alpha's page");
    let page = app
        .get(page_url(&s.alpha, &apex))
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_inertia();
    page.equals("settings.customerPaymentDays", Value::Null)
        .equals("settings.active", true);
    let history = page_history(&app, &ada, page_url(&s.alpha, &apex)).await;
    assert!(!json!(history).to_string().contains("pays late"));
    let audit = app.get("/alpha/settings/audit").acting_as(&ada).await.text();
    assert!(!audit.contains("pays late"));
    let filters: AuditFilters = serde_json::from_value(json!({})).expect("filters");
    let audit_sheet = audit_exports::sheet(&s.alpha, &filters, Visible::to(&ada, &s.alpha).await?).await?;
    assert!(!format!("{:?}", audit_sheet.rows).contains("pays late"));
    let contacts_sheet = partner_exports::sheet(
        &ada,
        &s.alpha,
        &serde_json::from_value(json!({ "status": "all" })).expect("filters"),
    )
    .await?;
    let apex_row = contacts_sheet
        .rows
        .iter()
        .find(|row| matches!(&row[0], Cell::Text(name) if name == "Apex Steel"))
        .expect("Apex in Alpha's export");
    assert!(!format!("{apex_row:?}").contains("pays late"));
    assert!(!format!("{apex_row:?}").contains("Count(77)"), "{apex_row:?}");
    assert!(!format!("{apex_row:?}").contains("Hidden"), "{apex_row:?}");

    // Beta's own export has them.
    let beta_admin = contact_manager_of(&s.beta, "Bo Admin", "bo@admin.test").await?;
    let beta_sheet = partner_exports::sheet(
        &beta_admin,
        &s.beta,
        &serde_json::from_value(json!({ "status": "all" })).expect("filters"),
    )
    .await?;
    let beta_rows = format!("{:?}", beta_sheet.rows);
    assert!(
        beta_rows.contains("pays late") && beta_rows.contains("Count(77)"),
        "{beta_rows}"
    );

    Ok(())
}

// --- Who may ---------------------------------------------------------------------------------

#[laravel::test]
async fn an_administrator_without_contact_permissions_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let admin = member_in(&s.alpha, "Al Admin", "al@admin.test", &[access::ADMINISTRATOR]).await?;

    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&admin)
        .json(json!({ "customer_payment_days": 5, "notes": "Hi" }))
        .await
        .assert_forbidden();
    app.post(hide_url(&s.alpha, &apex))
        .acting_as(&admin)
        .await
        .assert_forbidden();
    app.delete(hide_url(&s.alpha, &apex))
        .acting_as(&admin)
        .await
        .assert_forbidden();
    assert!(row(&s.alpha, &apex).await?.is_none());
    assert_eq!(settings_entries(&apex).await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_beta_only_user_cannot_change_alphas_settings_of_betas_own_contact(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Owned by Beta: owning grants nothing in Alpha.
    let bolt = customer_and_supplier(&s.beta, "Bolt Supply").await?;
    let bea = hider(&s.beta, "Bea Hider", "bea@hider.test").await?;

    for status in [
        app.put(settings_url(&s.alpha, &bolt))
            .acting_as(&bea)
            .json(json!({ "customer_payment_days": 5 }))
            .await
            .status(),
        app.post(hide_url(&s.alpha, &bolt)).acting_as(&bea).await.status(),
        app.delete(hide_url(&s.alpha, &bolt)).acting_as(&bea).await.status(),
    ] {
        assert!(matches!(status.as_u16(), 403 | 404), "got {status}");
    }
    assert!(row(&s.alpha, &bolt).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_super_admin_saves_and_hides_in_any_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let root = create!(User::factory() { name: "Sue Super", email: "sue@super.test", is_super_admin: true }).await?;

    app.put(settings_url(&s.beta, &apex))
        .acting_as(&root)
        .json(json!({ "customer_payment_days": 5, "supplier_payment_days": 6, "notes": "Root" }))
        .await
        .assert_redirect();
    app.post(hide_url(&s.beta, &apex))
        .acting_as(&root)
        .await
        .assert_redirect();

    let saved = row(&s.beta, &apex).await?.expect("Beta's row");
    assert_eq!(
        (saved.customer_payment_days, saved.supplier_payment_days),
        (Some(5), Some(6))
    );
    assert!(!saved.active);
    let page = app
        .get(page_url(&s.beta, &apex))
        .acting_as(&root)
        .await
        .assert_ok()
        .assert_inertia();
    page.equals("can.hide", true)
        .equals("can.editCustomerTerms", true)
        .equals("can.editSupplierTerms", true);

    Ok(())
}

#[laravel::test]
async fn the_page_offers_hide_and_terms_only_to_who_may(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    let half = member_in(
        &s.alpha,
        "Sam Sales",
        "sam@sales.test",
        &["sales_manager", "purchase_user"],
    )
    .await?;
    let manager = hider(&s.alpha, "Ada Hider", "ada@hider.test").await?;

    let can = async |user: &User| {
        let page = app
            .get(page_url(&s.alpha, &apex))
            .acting_as(user)
            .await
            .assert_ok()
            .assert_inertia();
        (
            page.prop("can.hide").cloned(),
            page.prop("can.editCustomerTerms").cloned(),
            page.prop("can.editSupplierTerms").cloned(),
        )
    };
    let no = Some(json!(false));
    let yes = Some(json!(true));
    assert_eq!(can(&viewer).await, (no.clone(), no.clone(), no.clone()));
    // customers:delete but not suppliers:delete: no Hide for a contact with both roles.
    assert_eq!(can(&half).await, (no.clone(), yes.clone(), yes.clone()));
    assert_eq!(can(&manager).await, (yes.clone(), yes.clone(), yes));

    Ok(())
}

#[laravel::test]
async fn guests_cannot_hide_or_show(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    set_terms(&s.alpha, &acme, Some(5), None).await?;

    let hide = app.post(hide_url(&s.alpha, &acme)).await.status().as_u16();
    assert!(matches!(hide, 302 | 303 | 401 | 419), "got {hide}");
    assert!(row(&s.alpha, &acme).await?.expect("a row").active);

    let mut saved = row(&s.alpha, &acme).await?.expect("a row");
    app::audit::transaction(async || {
        update!(saved { active: false }).await?;
        Ok(())
    })
    .await?;
    let show = app.delete(hide_url(&s.alpha, &acme)).await.status().as_u16();
    assert!(matches!(show, 302 | 303 | 401 | 419), "got {show}");
    assert!(!row(&s.alpha, &acme).await?.expect("a row").active);

    Ok(())
}

#[laravel::test]
async fn a_supplier_only_contact_in_beta_is_refused_to_betas_sales_user_but_saved_by_its_buyer(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = supplier(&s.alpha, "Bolt Supply").await?;
    let sales = member_in(&s.beta, "Sam Sales", "sam@sales.test", &["sales_manager"]).await?;
    let buyer = member_in(&s.beta, "Bob Buyer", "bob@buyer.test", &["purchase_manager"]).await?;

    app.put(settings_url(&s.beta, &bolt))
        .acting_as(&sales)
        .json(json!({ "supplier_payment_days": 5 }))
        .await
        .assert_forbidden();
    app.put(settings_url(&s.beta, &bolt))
        .acting_as(&buyer)
        .json(json!({ "supplier_payment_days": 5 }))
        .await
        .assert_redirect();
    app.post(hide_url(&s.beta, &bolt))
        .acting_as(&buyer)
        .await
        .assert_redirect();
    let saved = row(&s.beta, &bolt).await?.expect("Beta's row");
    assert_eq!(saved.supplier_payment_days, Some(5));
    assert!(!saved.active);

    Ok(())
}
