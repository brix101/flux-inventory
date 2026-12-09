//! This company's contact settings and Hide here (Sprint 9, slice 3): payment terms and notes
//! per company, who may change each, Hide here and Show here, and their history.

use crate::support::{
    customer, customer_and_supplier, entries, member_in, page_history, set_terms, supplier, two_companies,
};
use app::models::{Company, CompanyPartner, Partner, User};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Customer and supplier terms plus notes, as the settings card sends them.
fn terms(customer_days: Value, supplier_days: Value, notes: Value) -> Value {
    json!({
        "customer_payment_days": customer_days,
        "supplier_payment_days": supplier_days,
        "notes": notes,
    })
}

fn settings_url(company: &Company, partner: &Partner) -> String {
    format!("/{}/contacts/{}/settings", company.code, partner.id)
}

fn hide_url(company: &Company, partner: &Partner) -> String {
    format!("/{}/contacts/{}/company-archive", company.code, partner.id)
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

/// A member who edits customer and supplier terms in `company` (Sales and Purchase users).
async fn terms_editor(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    member_in(company, name, email, &["sales_own", "purchase_user"]).await
}

/// A member who may hide customers and suppliers in `company` (Sales and Purchase managers).
async fn hider(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    member_in(company, name, email, &["sales_manager", "purchase_manager"]).await
}

// --- Terms and notes ------------------------------------------------------------------------

#[laravel::test]
async fn betas_terms_do_not_change_alphas(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    set_terms(&s.alpha, &apex, Some(30), Some(45)).await?;
    let bea = terms_editor(&s.beta, "Bea Terms", "bea@terms.test").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    app.put(settings_url(&s.beta, &apex))
        .acting_as(&bea)
        .json(terms(json!(10), json!(20), json!("Call before delivery.")))
        .await
        .assert_redirect();

    assert_eq!(days(&s.beta, &apex).await?, (Some(10), Some(20)));
    assert_eq!(days(&s.alpha, &apex).await?, (Some(30), Some(45)));
    assert_eq!(row(&s.alpha, &apex).await?.and_then(|row| row.notes), None);

    let beta_page = app
        .get(page_url(&s.beta, &apex))
        .acting_as(&bea)
        .await
        .assert_ok()
        .assert_inertia();
    beta_page
        .equals("settings.customerPaymentDays", 10)
        .equals("settings.supplierPaymentDays", 20)
        .equals("settings.notes", "Call before delivery.")
        .equals("settings.active", true);
    let alpha_page = app
        .get(page_url(&s.alpha, &apex))
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_inertia();
    alpha_page
        .equals("settings.customerPaymentDays", 30)
        .equals("settings.supplierPaymentDays", 45)
        .equals("settings.notes", Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_first_save_creates_the_row_and_says_so(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let bea = terms_editor(&s.beta, "Bea Terms", "bea@terms.test").await?;
    assert!(row(&s.beta, &acme).await?.is_none());

    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .from(&page_url(&s.beta, &acme))
        .json(terms(json!(15), Value::Null, Value::Null))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .component("contacts/Form")
        .equals("settings.customerPaymentDays", 15)
        .flash("toast", "Beta settings for Acme Trading saved.");

    let saved = row(&s.beta, &acme).await?.expect("a row for Beta");
    assert_eq!(saved.customer_payment_days, Some(15));
    assert!(saved.active);

    Ok(())
}

#[laravel::test]
async fn customer_terms_need_customers_edit_and_supplier_terms_suppliers_edit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    set_terms(&s.alpha, &apex, Some(30), Some(45)).await?;
    let sales = member_in(&s.alpha, "Sal Sales", "sal@sales.test", &["sales_own"]).await?;
    let buyer = member_in(&s.alpha, "Bob Buyer", "bob@buyer.test", &["purchase_user"]).await?;

    // The field they may not edit is ignored, even when it would fail validation.
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&sales)
        .json(terms(json!(7), json!(999), Value::Null))
        .await
        .assert_redirect();
    assert_eq!(days(&s.alpha, &apex).await?, (Some(7), Some(45)));

    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&buyer)
        .json(terms(json!(-5), json!(60), Value::Null))
        .await
        .assert_redirect();
    assert_eq!(days(&s.alpha, &apex).await?, (Some(7), Some(60)));

    Ok(())
}

#[laravel::test]
async fn neither_edit_permission_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;

    // Refused before the form is checked: a 403, not the 422 the bad values would give.
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&viewer)
        .json(terms(json!(999), json!("abc"), json!("x".repeat(3000))))
        .await
        .assert_forbidden();
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&viewer)
        .json(terms(json!(5), json!(5), json!("Hi")))
        .await
        .assert_forbidden();
    assert!(row(&s.alpha, &apex).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn terms_for_a_role_the_contact_lacks_are_ignored(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let bolt = supplier(&s.alpha, "Bolt Supply").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(terms(json!(30), json!(60), Value::Null))
        .await
        .assert_redirect();
    app.put(settings_url(&s.alpha, &bolt))
        .acting_as(&ada)
        .json(terms(json!(30), json!(60), Value::Null))
        .await
        .assert_redirect();

    assert_eq!(days(&s.alpha, &acme).await?, (Some(30), None));
    assert_eq!(days(&s.alpha, &bolt).await?, (None, Some(60)));

    Ok(())
}

#[laravel::test]
async fn notes_save_with_either_edit_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let bolt = supplier(&s.alpha, "Bolt Supply").await?;
    let sales = member_in(&s.alpha, "Sal Sales", "sal@sales.test", &["sales_own"]).await?;
    let buyer = member_in(&s.alpha, "Bob Buyer", "bob@buyer.test", &["purchase_user"]).await?;

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&sales)
        .json(terms(Value::Null, Value::Null, json!("Pays by cheque.")))
        .await
        .assert_redirect();
    app.put(settings_url(&s.alpha, &bolt))
        .acting_as(&buyer)
        .json(terms(Value::Null, Value::Null, json!("Ships on Mondays.")))
        .await
        .assert_redirect();

    assert_eq!(
        row(&s.alpha, &acme).await?.and_then(|row| row.notes).as_deref(),
        Some("Pays by cheque.")
    );
    assert_eq!(
        row(&s.alpha, &bolt).await?.and_then(|row| row.notes).as_deref(),
        Some("Ships on Mondays.")
    );

    Ok(())
}

#[laravel::test]
async fn days_are_whole_numbers_from_0_to_365(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    for bad in [json!(-1), json!(366), json!(1.5), json!("abc"), json!("2.5")] {
        app.put(settings_url(&s.alpha, &apex))
            .acting_as(&ada)
            .json(terms(bad.clone(), bad.clone(), Value::Null))
            .await
            .assert_invalid(&["customer_payment_days", "supplier_payment_days"]);
    }
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(terms(Value::Null, Value::Null, json!("x".repeat(2001))))
        .await
        .assert_invalid(&["notes"]);
    assert!(row(&s.alpha, &apex).await?.is_none(), "nothing saved");

    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(terms(json!(0), json!("365"), json!("x".repeat(2000))))
        .await
        .assert_redirect();
    // 0 days is due at once, stored as empty like a blank field.
    assert_eq!(days(&s.alpha, &apex).await?, (None, Some(365)));

    // Empty means due at once: stored as NULL, not 0.
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(terms(json!(""), Value::Null, json!("")))
        .await
        .assert_redirect();
    let saved = row(&s.alpha, &apex).await?.expect("a row");
    assert_eq!((saved.customer_payment_days, saved.supplier_payment_days), (None, None));
    assert_eq!(saved.notes, None);

    Ok(())
}

#[laravel::test]
async fn a_browser_save_shows_its_errors_on_the_settings_card(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;
    let page = page_url(&s.alpha, &apex);

    // Both terms' errors at once, under `settings`, apart from the contact form's.
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .from(&page)
        .form([
            ("customer_payment_days", "400"),
            ("supplier_payment_days", "-2"),
            ("notes", ""),
        ])
        .await
        .assert_invalid_in("settings", &["customer_payment_days", "supplier_payment_days"]);
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .from(&page)
        .form([
            ("customer_payment_days", "30"),
            ("supplier_payment_days", ""),
            ("notes", ""),
        ])
        .await
        .assert_redirect_to(&page);
    assert_eq!(days(&s.alpha, &apex).await?, (Some(30), None));

    Ok(())
}

#[laravel::test]
async fn a_save_that_changes_nothing_writes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    // The defaults: no row is created.
    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(terms(Value::Null, Value::Null, Value::Null))
        .await
        .assert_redirect();
    assert!(row(&s.alpha, &acme).await?.is_none());

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(terms(json!(30), Value::Null, json!("Net 30")))
        .await
        .assert_redirect();
    let saved = row(&s.alpha, &acme).await?.expect("a row");
    let logged = entries(CompanyPartner::RECORD_TYPE, saved.id).await?.len();
    assert_eq!(logged, 1);

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(terms(json!(30), Value::Null, json!("Net 30")))
        .await
        .assert_redirect();
    assert_eq!(entries(CompanyPartner::RECORD_TYPE, saved.id).await?.len(), logged);

    Ok(())
}

#[laravel::test]
async fn clearing_terms_reads_due_at_once_and_zero_is_the_same(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(terms(json!(30), Value::Null, Value::Null))
        .await
        .assert_redirect();
    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(terms(json!(""), Value::Null, Value::Null))
        .await
        .assert_redirect();
    let saved = row(&s.alpha, &acme).await?.expect("a row");
    let logs = entries(CompanyPartner::RECORD_TYPE, saved.id).await?;
    let latest = logs.last().expect("an entry");
    assert_eq!(latest.changes.0.len(), 1);
    assert_eq!(latest.changes.0[0].field, "Customer payment terms");
    assert_eq!(latest.changes.0[0].old.as_deref(), Some("30 days"));
    assert_eq!(latest.changes.0[0].new.as_deref(), Some("Due at once"));

    // 0 days means the same as empty: stored empty, nothing changes, nothing is written.
    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(terms(json!(0), Value::Null, Value::Null))
        .await
        .assert_redirect();
    assert_eq!(days(&s.alpha, &acme).await?, (None, None));
    assert_eq!(entries(CompanyPartner::RECORD_TYPE, saved.id).await?.len(), logs.len());

    Ok(())
}

#[laravel::test]
async fn a_first_save_of_zero_days_creates_no_row(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&ada)
        .json(terms(json!(0), Value::Null, Value::Null))
        .await
        .assert_redirect();
    assert!(row(&s.alpha, &acme).await?.is_none(), "0 days is the default");

    Ok(())
}

#[laravel::test]
async fn a_save_without_the_terms_keeps_them(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    set_terms(&s.alpha, &apex, Some(15), Some(45)).await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;

    // The card sends only what changed: the terms left out stay as stored.
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(json!({ "notes": "Calls first." }))
        .await
        .assert_redirect();
    let saved = row(&s.alpha, &apex).await?.expect("a row");
    assert_eq!(
        (saved.customer_payment_days, saved.supplier_payment_days),
        (Some(15), Some(45))
    );
    assert_eq!(saved.notes.as_deref(), Some("Calls first."));

    // And the notes left out stay too.
    app.put(settings_url(&s.alpha, &apex))
        .acting_as(&ada)
        .json(json!({ "supplier_payment_days": "60" }))
        .await
        .assert_redirect();
    let saved = row(&s.alpha, &apex).await?.expect("a row");
    assert_eq!(
        (saved.customer_payment_days, saved.supplier_payment_days),
        (Some(15), Some(60))
    );
    assert_eq!(saved.notes.as_deref(), Some("Calls first."));

    Ok(())
}

// --- Hide here ------------------------------------------------------------------------------

#[laravel::test]
async fn hiding_in_beta_leaves_alpha_alone(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let ben = hider(&s.beta, "Ben Hider", "ben@hider.test").await?;
    let ada = hider(&s.alpha, "Ada Hider", "ada@hider.test").await?;

    app.post(hide_url(&s.beta, &apex))
        .acting_as(&ben)
        .from(&page_url(&s.beta, &apex))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", "Apex Steel hidden in Beta.");

    assert!(!row(&s.beta, &apex).await?.expect("Beta's row").active);
    assert!(row(&s.alpha, &apex).await?.is_none());
    // Still opens where it's hidden.
    let page = app
        .get(page_url(&s.beta, &apex))
        .acting_as(&ben)
        .await
        .assert_ok()
        .assert_inertia();
    page.equals("settings.active", false).equals("can.hide", true);
    let page = app
        .get(page_url(&s.alpha, &apex))
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_inertia();
    page.equals("settings.active", true);

    Ok(())
}

#[laravel::test]
async fn hide_then_show_writes_hidden_then_shown_once_each(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = hider(&s.alpha, "Ada Hider", "ada@hider.test").await?;

    app.post(hide_url(&s.alpha, &acme))
        .acting_as(&ada)
        .await
        .assert_redirect();
    // Hiding again changes nothing, so writes nothing.
    app.post(hide_url(&s.alpha, &acme))
        .acting_as(&ada)
        .await
        .assert_redirect();
    app.delete(hide_url(&s.alpha, &acme))
        .acting_as(&ada)
        .from(&page_url(&s.alpha, &acme))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("toast", "Acme Trading shown in Alpha again.");
    app.delete(hide_url(&s.alpha, &acme))
        .acting_as(&ada)
        .await
        .assert_redirect();

    let saved = row(&s.alpha, &acme).await?.expect("a row");
    assert!(saved.active);
    let events: Vec<String> = entries(CompanyPartner::RECORD_TYPE, saved.id)
        .await?
        .into_iter()
        .map(|log| log.event)
        .collect();
    assert_eq!(events, ["partner.hidden", "partner.shown"]);

    Ok(())
}

#[laravel::test]
async fn showing_a_contact_never_hidden_creates_no_row(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = hider(&s.alpha, "Ada Hider", "ada@hider.test").await?;

    app.delete(hide_url(&s.alpha, &acme))
        .acting_as(&ada)
        .await
        .assert_redirect();
    assert!(row(&s.alpha, &acme).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn hiding_needs_the_delete_permission_of_every_role(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    // customers:delete only (and suppliers:view, to open Apex as a supplier too).
    let sales_manager = member_in(
        &s.alpha,
        "Sam Sales",
        "sam@sales.test",
        &["sales_manager", "purchase_user"],
    )
    .await?;
    let editor = terms_editor(&s.alpha, "Ed Editor", "ed@editor.test").await?;

    app.post(hide_url(&s.alpha, &apex))
        .acting_as(&sales_manager)
        .await
        .assert_forbidden();
    app.delete(hide_url(&s.alpha, &apex))
        .acting_as(&sales_manager)
        .await
        .assert_forbidden();
    app.post(hide_url(&s.alpha, &acme))
        .acting_as(&editor)
        .await
        .assert_forbidden();
    assert!(row(&s.alpha, &apex).await?.is_none());
    assert!(row(&s.alpha, &acme).await?.is_none());

    // A customer-only contact needs customers:delete alone.
    app.post(hide_url(&s.alpha, &acme))
        .acting_as(&sales_manager)
        .await
        .assert_redirect();
    assert!(!row(&s.alpha, &acme).await?.expect("a row").active);

    Ok(())
}

#[laravel::test]
async fn hiding_a_contact_with_both_roles_needs_both_delete_permissions(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let ada = hider(&s.alpha, "Ada Hider", "ada@hider.test").await?;

    app.post(hide_url(&s.alpha, &apex))
        .acting_as(&ada)
        .await
        .assert_redirect();
    assert!(!row(&s.alpha, &apex).await?.expect("a row").active);

    Ok(())
}

// --- History, used by -----------------------------------------------------------------------

#[laravel::test]
async fn betas_settings_never_show_in_alphas_history_or_audit_log(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    let bea = hider(&s.beta, "Bea Hider", "bea@hider.test").await?;
    // Sees every contact in Alpha and reads its Audit log.
    let ada = member_in(
        &s.alpha,
        "Ada Admin",
        "ada@admin.test",
        &["sales_manager", "purchase_manager", app::access::ADMINISTRATOR],
    )
    .await?;
    let bea_admin = member_in(
        &s.beta,
        "Bea Admin",
        "bea@admin.test",
        &["sales_manager", "purchase_manager", app::access::ADMINISTRATOR],
    )
    .await?;

    app.put(settings_url(&s.beta, &apex))
        .acting_as(&bea)
        .json(terms(json!(10), json!(20), json!("Beta only")))
        .await
        .assert_redirect();
    app.post(hide_url(&s.beta, &apex))
        .acting_as(&bea)
        .await
        .assert_redirect();

    let is_settings = |entry: &Value| entry["recordType"] == "partner_settings";
    let beta_history = page_history(&app, &bea, page_url(&s.beta, &apex)).await;
    assert_eq!(beta_history.iter().filter(|entry| is_settings(entry)).count(), 2);
    let alpha_history = page_history(&app, &ada, page_url(&s.alpha, &apex)).await;
    assert!(!alpha_history.iter().any(is_settings), "{alpha_history:?}");

    let audit_rows = async |user: &User, code: &str| {
        let page = app
            .get(format!("/{code}/settings/audit"))
            .acting_as(user)
            .await
            .assert_ok()
            .assert_inertia();
        page.prop("entries.data")
            .and_then(Value::as_array)
            .cloned()
            .expect("rows")
    };
    assert!(!audit_rows(&ada, "alpha").await.iter().any(is_settings));
    assert_eq!(
        audit_rows(&bea_admin, "beta")
            .await
            .iter()
            .filter(|row| is_settings(row))
            .count(),
        2
    );

    Ok(())
}

#[laravel::test]
async fn alphas_page_lists_beta_as_a_user_once_beta_saves_terms(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = terms_editor(&s.alpha, "Ada Terms", "ada@terms.test").await?;
    let bea = terms_editor(&s.beta, "Bea Terms", "bea@terms.test").await?;

    let used_by = async || {
        let page = app
            .get(page_url(&s.alpha, &acme))
            .acting_as(&ada)
            .await
            .assert_ok()
            .assert_inertia();
        page.prop("partner.usedBy").cloned().expect("usedBy")
    };
    assert_eq!(used_by().await, json!([]));

    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(terms(json!(30), Value::Null, Value::Null))
        .await
        .assert_redirect();

    let listed = used_by().await;
    let names: Vec<&str> = listed
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(names, ["Beta"]);

    Ok(())
}

// --- Who may reach it -----------------------------------------------------------------------

#[laravel::test]
async fn a_sales_user_cannot_touch_a_supplier_only_contact(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = supplier(&s.alpha, "Bolt Supply").await?;
    // customers:edit and customers:delete, but no suppliers:view.
    let sales = member_in(&s.alpha, "Sam Sales", "sam@sales.test", &["sales_manager"]).await?;

    app.put(settings_url(&s.alpha, &bolt))
        .acting_as(&sales)
        .json(terms(Value::Null, Value::Null, json!("Hi")))
        .await
        .assert_forbidden();
    // A bad value still gets the 403, so nothing about the form leaks.
    app.put(settings_url(&s.alpha, &bolt))
        .acting_as(&sales)
        .json(terms(Value::Null, Value::Null, json!("x".repeat(3000))))
        .await
        .assert_forbidden();
    app.post(hide_url(&s.alpha, &bolt))
        .acting_as(&sales)
        .await
        .assert_forbidden();
    app.delete(hide_url(&s.alpha, &bolt))
        .acting_as(&sales)
        .await
        .assert_forbidden();
    assert!(row(&s.alpha, &bolt).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_cannot_change_betas_settings(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = hider(&s.alpha, "Ada Hider", "ada@hider.test").await?;

    let put = app
        .put(settings_url(&s.beta, &acme))
        .acting_as(&ada)
        .json(terms(json!(5), Value::Null, json!("Hi")))
        .await;
    assert!(matches!(put.status().as_u16(), 403 | 404), "got {}", put.status());
    let hide = app.post(hide_url(&s.beta, &acme)).acting_as(&ada).await;
    assert!(matches!(hide.status().as_u16(), 403 | 404), "got {}", hide.status());
    let show = app.delete(hide_url(&s.beta, &acme)).acting_as(&ada).await;
    assert!(matches!(show.status().as_u16(), 403 | 404), "got {}", show.status());
    assert!(row(&s.beta, &acme).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn an_unknown_contact_is_not_found(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ada = hider(&s.alpha, "Ada Hider", "ada@hider.test").await?;

    app.put("/alpha/contacts/999999/settings")
        .acting_as(&ada)
        .json(terms(json!(5), Value::Null, Value::Null))
        .await
        .assert_not_found();
    app.post("/alpha/contacts/999999/company-archive")
        .acting_as(&ada)
        .await
        .assert_not_found();
    app.delete("/alpha/contacts/999999/company-archive")
        .acting_as(&ada)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn guests_are_sent_to_log_in(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    app.put(settings_url(&s.alpha, &acme))
        .json(terms(json!(5), Value::Null, Value::Null))
        .await
        .assert_unauthorized();
    assert!(row(&s.alpha, &acme).await?.is_none());

    Ok(())
}
