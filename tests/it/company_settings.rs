//! Sprint 13 slice 2: Settings → Company with the SKU sequence. Who may open and save it, the
//! page's props, field errors, the one history entry per save (and the "Next SKU number" line in
//! the companies sharing the prefix), and the sharing note. The SKU engine itself is tested in
//! `sku_numbering`.

use crate::support::{
    assert_cannot_reach, entries, gamma, join, manager_of, member_in, page_history, product, put_in_groups,
    two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::models::{AuditLog, Company, Group, User};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

/// Mid-2026 in Manila (the factory's timezone): today's default prefix is P26.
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

async fn stored(company: &Company) -> laravel::Result<Company> {
    Company::query()
        .filter(Company::id.eq(company.id))
        .first_or_fail()
        .await
}

async fn use_prefix(company: &Company, prefix: &str) -> laravel::Result<()> {
    let mut company = company.clone();
    audit::transaction(async || update!(company { sku_prefix: prefix }).await).await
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

async fn error(app: &Application, user: &User, changes: Value, field: &str) -> String {
    let response = save(app, user, "alpha", changes).await;
    response.assert_invalid(&[field]);
    response.json()["errors"][field][0]
        .as_str()
        .expect("a message")
        .to_owned()
}

// ---------------------------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_page_shows_the_company_and_its_next_sku(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    product(&s.beta, "Existing", "P2600041").await?;

    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    let page = page.component("settings/company/Edit");

    assert_eq!(page.prop("company.code"), Some(&json!("alpha")));
    assert_eq!(page.prop("company.currency"), Some(&json!("PHP")));
    assert_eq!(page.prop("company.timezone"), Some(&json!("Asia/Manila")));
    assert_eq!(page.prop("today"), Some(&json!("2026-06-01")));
    assert_eq!(
        page.prop("products"),
        Some(&json!({
            "skuPrefix": "P{yy}",
            "skuPadding": 5,
            "nextSkuNumber": 42,
            "nextSku": "P2600042",
            "defaultSkuPrefix": "P{yy}",
            "sharedWith": ["Beta"],
        }))
    );
    // History is deferred, so the first load doesn't wait for it.
    assert!(page.prop("history").is_none());

    Ok(())
}

#[laravel::test]
async fn the_page_uses_the_company_local_date(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // 1 January 2027 in Manila, still 2026 in UTC.
    app.travel_to(at("2026-12-31T20:00:00Z"));
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("today"), Some(&json!("2027-01-01")));
    assert_eq!(page.prop("products.nextSku"), Some(&json!("P2700001")));

    Ok(())
}

#[laravel::test]
async fn the_history_aside_lists_the_company_entries(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    save(&app, &ana, "alpha", json!({ "sku_prefix": "ALP-{yy}-" }))
        .await
        .assert_redirect();

    let history = page_history(&app, &ana, "/alpha/settings/company".to_owned()).await;
    assert_eq!(history[0]["recordType"], "company");
    assert_eq!(history[0]["userName"], "Ana Reyes");
    assert_eq!(history[0]["changes"][0]["field"], "SKU prefix");
    assert_eq!(history[0]["changes"][0]["new"], "ALP-{yy}-");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Who may open and save it
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_member_without_settings_view_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let carl = member_in(
        &s.alpha,
        "Carl Cruz",
        "carl@settings.test",
        &["sales_all", "inventory_user"],
    )
    .await?;

    app.get("/alpha/settings/company")
        .acting_as(&carl)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn a_member_without_settings_view_cannot_save(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let carl = member_in(&s.alpha, "Carl Cruz", "carl@settings.test", &["sales_all"]).await?;

    save(&app, &carl, "alpha", json!({ "sku_prefix": "ALP-" }))
        .await
        .assert_forbidden();
    assert_eq!(stored(&s.alpha).await?.sku_prefix, "P{yy}");

    Ok(())
}

#[laravel::test]
async fn settings_view_alone_opens_the_page_read_only(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let vic = settings_viewer(&s.alpha).await?;

    let response = app.get("/alpha/settings/company").acting_as(&vic).await;
    response.assert_ok().assert_inertia().component("settings/company/Edit");

    Ok(())
}

#[laravel::test]
async fn settings_view_alone_cannot_save(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let vic = settings_viewer(&s.alpha).await?;
    let before = entries("company", s.alpha.id).await?.len();

    save(
        &app,
        &vic,
        "alpha",
        json!({ "sku_prefix": "ALP-", "sku_padding": 6, "next_sku_number": 500 }),
    )
    .await
    .assert_forbidden();

    let kept = stored(&s.alpha).await?;
    assert_eq!((kept.sku_prefix.as_str(), kept.sku_padding), ("P{yy}", 5));
    assert_eq!(app::numbering::peek_sku(&kept).await?, "P2600001");
    assert_eq!(entries("company", s.alpha.id).await?.len(), before);

    Ok(())
}

#[laravel::test]
async fn an_alpha_administrator_cannot_save_beta_where_she_is_not_one(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["sales_own", "inventory_user"]).await?;

    app.get("/beta/settings/company")
        .acting_as(&ana)
        .await
        .assert_forbidden();
    save(&app, &ana, "beta", json!({ "sku_prefix": "BET-" }))
        .await
        .assert_forbidden();
    assert_eq!(stored(&s.beta).await?.sku_prefix, "P{yy}");

    Ok(())
}

#[laravel::test]
async fn another_company_settings_are_out_of_reach(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    assert_cannot_reach(&app, &ana, "/beta/settings/company").await;
    let status = save(&app, &ana, "beta", json!({ "sku_prefix": "BET-" }))
        .await
        .status()
        .as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    assert_eq!(stored(&s.beta).await?.sku_prefix, "P{yy}");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Saving and its history
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn one_save_writes_one_entry_with_each_change(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let alpha_before = entries("company", s.alpha.id).await?.len();
    let beta_before = entries("company", s.beta.id).await?.len();

    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "ALP-{yy}-", "sku_padding": 6, "next_sku_number": 500 }),
    )
    .await
    .assert_redirect();

    let alpha = stored(&s.alpha).await?;
    assert_eq!((alpha.sku_prefix.as_str(), alpha.sku_padding), ("ALP-{yy}-", 6));
    assert_eq!(app::numbering::peek_sku(&alpha).await?, "ALP-26-000500");

    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), alpha_before + 1, "one entry");
    let log = logs.last().unwrap();
    assert_eq!(log.event, "updated");
    assert_eq!(log.user_name, "Ana Reyes");
    assert_eq!(
        lines(log),
        vec![
            line("SKU prefix", "P{yy}", "ALP-{yy}-"),
            line("SKU digits", "5", "6"),
            line("Next SKU number", "1", "500"),
        ]
    );
    // Alpha left the shared P26 series, so Beta's next SKU didn't move.
    assert_eq!(entries("company", s.beta.id).await?.len(), beta_before);
    assert_eq!(app::numbering::peek_sku(&s.beta).await?, "P2600001");

    // In Alpha's Audit log.
    let response = app.get("/alpha/settings/audit").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    let ids: Vec<i64> = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .expect("entries")
        .iter()
        .filter_map(|row| row["id"].as_i64())
        .collect();
    assert!(ids.contains(&log.id));

    Ok(())
}

#[laravel::test]
async fn a_next_number_on_the_shared_prefix_shows_in_the_sharing_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let beta_before = entries("company", s.beta.id).await?.len();

    save(&app, &ana, "alpha", json!({ "sku_padding": 6, "next_sku_number": 500 }))
        .await
        .assert_redirect();

    let alpha_log = entries("company", s.alpha.id).await?.pop().unwrap();
    assert_eq!(
        lines(&alpha_log),
        vec![line("SKU digits", "5", "6"), line("Next SKU number", "1", "500")]
    );
    let beta_logs = entries("company", s.beta.id).await?;
    assert_eq!(beta_logs.len(), beta_before + 1);
    let beta_log = beta_logs.last().unwrap();
    assert_eq!(beta_log.company_id, Some(s.beta.id));
    assert_eq!(lines(beta_log), vec![line("Next SKU number", "1", "500")]);
    assert_eq!(app::numbering::peek_sku(&s.beta).await?, "P2600500");

    Ok(())
}

#[laravel::test]
async fn a_save_without_changes_writes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let before = AuditLog::query().get().await?.len();

    // The next number the page showed, sent back unchanged.
    save(&app, &ana, "alpha", json!({ "next_sku_number": 1 }))
        .await
        .assert_redirect();
    save(&app, &ana, "alpha", json!({})).await.assert_redirect();

    assert_eq!(AuditLog::query().get().await?.len(), before);

    Ok(())
}

#[laravel::test]
async fn a_name_currency_or_code_sent_is_ignored(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({
            "name": "Renamed",
            "code": "renamed",
            "currency": "USD",
            "timezone": "UTC",
            "is_active": false,
            "sku_prefix": "ALP-",
        }),
    )
    .await
    .assert_redirect();

    let alpha = stored(&s.alpha).await?;
    assert_eq!(alpha.sku_prefix, "ALP-");
    assert_eq!(
        (
            alpha.name.as_str(),
            alpha.code.as_str(),
            alpha.currency.as_str(),
            alpha.timezone.as_str()
        ),
        ("Alpha", "alpha", "PHP", "Asia/Manila")
    );
    assert!(alpha.is_active);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Field errors
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn bad_patterns_are_refused_on_the_prefix_field(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    for (pattern, message) in [
        ("", "Enter a prefix."),
        (
            "alp-",
            "Use capital letters, digits, - / . _ and {year}, {yy}, {month}.",
        ),
        (
            "{date}-",
            "Use capital letters, digits, - / . _ and {year}, {yy}, {month}.",
        ),
        (
            "ALP1",
            "End the prefix with a capital letter, one of - / . _ or {year}, {yy}, {month}, not a digit.",
        ),
        (
            "P{year}1",
            "End the prefix with a capital letter, one of - / . _ or {year}, {yy}, {month}, not a digit.",
        ),
        ("ALP-{month}", "Use {month} together with {year} or {yy}."),
        ("ABCDEFGHIJKLMNOPQRSTU", "Use at most 20 characters."),
    ] {
        assert_eq!(
            error(&app, &ana, json!({ "sku_prefix": pattern }), "sku_prefix").await,
            message,
            "{pattern:?}"
        );
    }
    assert_eq!(stored(&s.alpha).await?.sku_prefix, "P{yy}");

    for allowed in ["ALP{year}", "P{yy}{month}", "ALP-"] {
        save(&app, &ana, "alpha", json!({ "sku_prefix": allowed }))
            .await
            .assert_redirect();
        assert_eq!(stored(&s.alpha).await?.sku_prefix, allowed);
    }

    Ok(())
}

#[laravel::test]
async fn digits_outside_one_to_ten_are_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    for digits in [0, 11, -1] {
        assert_eq!(
            error(&app, &ana, json!({ "sku_padding": digits }), "sku_padding").await,
            "Pick from 1 to 10 digits.",
            "{digits}"
        );
    }
    assert_eq!(stored(&s.alpha).await?.sku_padding, 5);

    Ok(())
}

#[laravel::test]
async fn a_bad_next_number_is_refused_and_nothing_is_saved(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    product(&s.alpha, "Existing", "P2600120").await?;
    let before = AuditLog::query().get().await?.len();

    for (number, message) in [
        (json!(0), "Pick a number from 1 to 999,999,999."),
        (json!(1_000_000_000_i64), "Pick a number from 1 to 999,999,999."),
        (json!(null), "Enter the next number."),
        (json!(120), "P2600120 already exists. Pick 121 or more."),
    ] {
        let changes = json!({ "sku_padding": 6, "next_sku_number": number });
        assert_eq!(error(&app, &ana, changes, "next_sku_number").await, message, "{number}");
    }

    // The digits from the same save were rolled back with it.
    assert_eq!(stored(&s.alpha).await?.sku_padding, 5);
    assert_eq!(AuditLog::query().get().await?.len(), before);
    assert_eq!(app::numbering::peek_sku(&s.alpha).await?, "P2600121");

    Ok(())
}

#[laravel::test]
async fn every_field_error_comes_back_at_once(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "alp", "sku_padding": 0, "next_sku_number": 0 }),
    )
    .await
    .assert_invalid(&["sku_prefix", "sku_padding", "next_sku_number"]);
    assert_eq!(stored(&s.alpha).await?.sku_prefix, "P{yy}");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The sharing note
// ---------------------------------------------------------------------------------------------

async fn shared_with(app: &Application, user: &User, code: &str) -> Value {
    let response = app.get(format!("/{code}/settings/company")).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("products.sharedWith").cloned().expect("sharedWith")
}

#[laravel::test]
async fn the_sharing_note_names_only_the_other_companies(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    gamma().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    // Everyone starts on the default P{yy}.
    assert_eq!(shared_with(&app, &ana, "alpha").await, json!(["Beta", "Gamma"]));

    save(&app, &ana, "alpha", json!({ "sku_prefix": "ALP-{yy}-" }))
        .await
        .assert_redirect();
    assert_eq!(shared_with(&app, &ana, "alpha").await, json!([]));

    Ok(())
}

#[laravel::test]
async fn the_page_warns_when_another_pattern_fills_in_the_same_prefix(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    use_prefix(&s.alpha, "ALP-{yy}-").await?;
    use_prefix(&s.beta, "ALP-{year}-").await?;
    assert_eq!(shared_with(&app, &ana, "alpha").await, json!([]));

    // Another pattern, the same text today: they share the counter.
    use_prefix(&s.beta, "ALP-26-").await?;
    assert_eq!(shared_with(&app, &ana, "alpha").await, json!(["Beta"]));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Fix round 1
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_history_aside_lists_only_the_settings_saves(app: Application) -> laravel::Result<()> {
    let _mail = laravel::mail::fake();
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    app::export::log(&s.alpha, "Products", "No filters", 3).await?;
    app.post("/alpha/settings/users")
        .acting_as(&ana)
        .json(json!({ "email": "new@invitee.test" }))
        .await
        .assert_redirect();
    save(&app, &ana, "alpha", json!({ "sku_prefix": "ALP-" }))
        .await
        .assert_redirect();

    let history = page_history(&app, &ana, "/alpha/settings/company".to_owned()).await;
    let events: Vec<&str> = history.iter().filter_map(|entry| entry["event"].as_str()).collect();
    // The save and the company's creation; no export, no invitation.
    assert_eq!(events, ["updated", "created"], "{history:?}");
    assert!(!format!("{history:?}").contains("new@invitee.test"));

    Ok(())
}

#[laravel::test]
async fn every_field_error_comes_back_with_wrong_types(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "alp", "sku_padding": "x", "next_sku_number": "abc" }),
    )
    .await;
    response.assert_invalid(&["sku_prefix", "sku_padding", "next_sku_number"]);
    let errors = &response.json()["errors"];
    assert_eq!(errors["sku_padding"][0], "Pick from 1 to 10 digits.");
    assert_eq!(errors["next_sku_number"][0], "Pick a number from 1 to 999,999,999.");
    assert_eq!(
        errors["sku_prefix"][0],
        "Use capital letters, digits, - / . _ and {year}, {yy}, {month}."
    );

    assert_eq!(
        error(&app, &ana, json!({ "sku_padding": 99_999 }), "sku_padding").await,
        "Pick from 1 to 10 digits."
    );
    assert_eq!(stored(&s.alpha).await?.sku_prefix, "P{yy}");

    Ok(())
}

#[laravel::test]
async fn each_sharing_company_line_reads_from_its_own_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    // P2612345 counts in Alpha's 5-digit series but not in Beta's 4-digit one.
    let mut beta = s.beta.clone();
    audit::transaction(async || update!(beta { sku_padding: 4_i16 }).await).await?;
    product(&s.alpha, "Existing", "P2612345").await?;
    let beta_old = app::numbering::peek_sku_number(&beta).await?;
    assert_eq!(beta_old, 1);

    save(&app, &ana, "alpha", json!({ "next_sku_number": 20_000 }))
        .await
        .assert_redirect();

    let alpha_log = entries("company", s.alpha.id).await?.pop().unwrap();
    assert_eq!(lines(&alpha_log), vec![line("Next SKU number", "12346", "20000")]);
    let beta_log = entries("company", s.beta.id).await?.pop().unwrap();
    assert_eq!(lines(&beta_log), vec![line("Next SKU number", "1", "20000")]);

    Ok(())
}

#[laravel::test]
async fn an_inactive_company_neither_shares_nor_gets_lines(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let mut beta = s.beta.clone();
    audit::transaction(async || update!(beta { is_active: false }).await).await?;
    let beta_before = entries("company", s.beta.id).await?.len();

    assert_eq!(shared_with(&app, &ana, "alpha").await, json!([]));
    save(&app, &ana, "alpha", json!({ "next_sku_number": 500 }))
        .await
        .assert_redirect();
    assert_eq!(entries("company", s.beta.id).await?.len(), beta_before);

    Ok(())
}
