//! Sprint 13 slice 2, the tester's edges for Settings → Company: the permission matrix (super
//! admin, read-only viewers, other companies), what Beta's page may show of Alpha, crafted
//! bodies, the CSRF guard, history in every sharing company (and in none on a failed or empty
//! save), the `today` prop around Manila midnight and the sharing note.

use crate::support::{
    entries, gamma, join, manager_of, member_in, page_history, product, put_in_groups, two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::models::{AuditLog, Company, Group, User};
use app::numbering;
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

async fn use_timezone(company: &Company, timezone: &str) -> laravel::Result<()> {
    let mut company = company.clone();
    audit::transaction(async || update!(company { timezone: timezone }).await).await
}

/// A member of `company` whose only group is a custom one holding `settings:view` alone.
async fn settings_viewer(company: &Company, email: &str) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Vic Viewer", email: email }).await?;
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

async fn save_raw(app: &Application, user: &User, body: Value) -> TestResponse {
    app.put("/alpha/settings/company").acting_as(user).json(body).await
}

/// Every audit entry, to prove a refused save wrote none.
async fn all_logs() -> laravel::Result<usize> {
    Ok(AuditLog::query().get().await?.len())
}

/// The ids in a company's Audit log page as `user` sees it.
async fn audit_log_ids(app: &Application, user: &User, code: &str) -> Vec<i64> {
    let response = app.get(format!("/{code}/settings/audit")).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("entries.data")
        .and_then(Value::as_array)
        .expect("entries")
        .iter()
        .filter_map(|row| row["id"].as_i64())
        .collect()
}

/// Alpha's settings, the counter and every log are as two_companies left them.
async fn assert_alpha_unchanged(alpha: &Company, logs_before: usize) -> laravel::Result<()> {
    let kept = stored(alpha).await?;
    assert_eq!((kept.sku_prefix.as_str(), kept.sku_padding), ("P{yy}", 5));
    assert_eq!(numbering::peek_sku(&kept).await?, "P2600001");
    assert_eq!(all_logs().await?, logs_before, "no entry");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Who may open and save it
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_super_admin_opens_and_saves_any_company_without_joining(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let root = create!(User::factory() { name: "Sue Super", email: "sue@super.test", is_super_admin: true }).await?;

    let response = app.get("/beta/settings/company").acting_as(&root).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("company.code"), Some(&json!("beta")));

    save(
        &app,
        &root,
        "beta",
        json!({ "sku_prefix": "BET-{yy}-", "next_sku_number": 7 }),
    )
    .await
    .assert_redirect();
    let beta = stored(&s.beta).await?;
    assert_eq!(numbering::peek_sku(&beta).await?, "BET-26-00007");
    let log = entries("company", s.beta.id).await?.pop().unwrap();
    assert_eq!(log.user_name, "Sue Super");
    assert_eq!(
        lines(&log),
        vec![
            line("SKU prefix", "P{yy}", "BET-{yy}-"),
            line("Next SKU number", "1", "7")
        ]
    );

    Ok(())
}

#[laravel::test]
async fn the_read_only_viewer_gets_no_edit_permission_to_show_save(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let vic = settings_viewer(&s.alpha, "vic@viewer.test").await?;

    // The page hides Save and disables the fields from `auth.permissions`.
    let response = app.get("/alpha/settings/company").acting_as(&vic).await;
    let page = response.assert_ok().assert_inertia();
    let permissions = page.prop("auth.permissions").cloned().expect("permissions");
    let permissions: Vec<&str> = permissions
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(permissions.contains(&"settings:view"), "{permissions:?}");
    assert!(!permissions.contains(&"settings:edit"), "{permissions:?}");

    Ok(())
}

#[laravel::test]
async fn a_viewer_is_refused_before_the_body_is_read(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let vic = settings_viewer(&s.alpha, "vic@viewer.test").await?;
    let before = all_logs().await?;

    // A broken body still gets 403, not field errors that would confirm the form's shape.
    save_raw(&app, &vic, json!({ "sku_prefix": "bad", "sku_padding": "x" }))
        .await
        .assert_forbidden();
    save_raw(&app, &vic, json!({})).await.assert_forbidden();
    assert_alpha_unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn settings_edit_without_view_cannot_open_the_page(app: Application) -> laravel::Result<()> {
    // An override granting only settings:edit: the save checks settings:edit, the page
    // settings:view. Document what a crafted grant gets.
    let s = two_companies().await?;
    mid_2026(&app);
    let eddie = create!(User::factory() { name: "Eddie Editor", email: "eddie@editor.test" }).await?;
    join(&s.alpha, &eddie).await?;
    audit::transaction(async || {
        let editors = create!(Group {
            company_id: s.alpha.id,
            name: "Settings editors",
        })
        .await?;
        access::set_group_permissions(&editors, &[Permission::SettingsEdit]).await?;
        access::add_to_group(&editors, &eddie).await
    })
    .await?;

    app.get("/alpha/settings/company")
        .acting_as(&eddie)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_gets_403_on_beta(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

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
async fn a_beta_administrator_is_refused_on_alpha_and_ana_saves_only_alpha(app: Application) -> laravel::Result<()> {
    // Ana is Administrator in Alpha and a plain member in Beta; Ben is Administrator in Beta only.
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["sales_own", "inventory_user"]).await?;
    let ben = manager_of(&s.beta, "Ben Bautista", "ben@settings.test").await?;

    save(&app, &ana, "beta", json!({ "sku_padding": 7 }))
        .await
        .assert_forbidden();
    save(&app, &ben, "alpha", json!({ "sku_padding": 7 }))
        .await
        .assert_forbidden();
    save(&app, &ana, "alpha", json!({ "sku_padding": 7 }))
        .await
        .assert_redirect();
    save(&app, &ben, "beta", json!({ "sku_padding": 8 }))
        .await
        .assert_redirect();

    assert_eq!(stored(&s.alpha).await?.sku_padding, 7);
    assert_eq!(stored(&s.beta).await?.sku_padding, 8);

    Ok(())
}

#[laravel::test]
async fn guests_are_sent_to_login_or_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    let page = app.get("/alpha/settings/company").await;
    assert!(page.status().is_redirection(), "got {}", page.status());
    let status = app
        .put("/alpha/settings/company")
        .json(form(json!({ "sku_prefix": "ALP-" })))
        .await
        .status()
        .as_u16();
    assert!(matches!(status, 302 | 303 | 401 | 419), "got {status}");
    assert_eq!(stored(&s.alpha).await?.sku_prefix, "P{yy}");

    Ok(())
}

#[laravel::test]
async fn a_cross_site_put_without_a_token_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let before = all_logs().await?;

    app.put("/alpha/settings/company")
        .acting_as(&ana)
        .header("sec-fetch-site", "cross-site")
        .json(form(json!({ "sku_prefix": "EVIL-", "next_sku_number": 900 })))
        .await
        .assert_status(419);
    app.put("/alpha/settings/company")
        .acting_as(&ana)
        .header("sec-fetch-site", "cross-site")
        .form([
            ("sku_prefix", "EVIL-"),
            ("sku_padding", "5"),
            ("next_sku_number", "900"),
        ])
        .await
        .assert_status(419);
    // An Inertia visit goes back to the page instead (the shell's page-expired notice).
    app.put("/alpha/settings/company")
        .acting_as(&ana)
        .from("/alpha/settings/company")
        .header("sec-fetch-site", "cross-site")
        .header("x-inertia", "true")
        .json(form(json!({ "sku_prefix": "EVIL-" })))
        .await
        .assert_status(303);

    assert_alpha_unchanged(&s.alpha, before).await
}

// ---------------------------------------------------------------------------------------------
// What Beta's page shows of Alpha
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn beta_page_never_shows_alpha_settings(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let ben = manager_of(&s.beta, "Ben Bautista", "ben@settings.test").await?;
    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "ALPX{yy}-", "sku_padding": 7, "next_sku_number": 4321 }),
    )
    .await
    .assert_redirect();
    // Beta now uses the same pattern, so they share the counter and the note names Alpha.
    use_prefix(&s.beta, "ALPX{yy}-").await?;

    let response = app.get("/beta/settings/company").acting_as(&ben).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("company.code"), Some(&json!("beta")));
    assert_eq!(page.prop("company.id"), Some(&json!(s.beta.id)));
    assert_eq!(page.prop("products.skuPadding"), Some(&json!(5)), "Beta's own digits");
    assert_eq!(page.prop("products.sharedWith"), Some(&json!(["Alpha"])), "names only");
    // The shared counter is the one thing Beta sees move (it hands out Beta's next SKU too).
    assert_eq!(page.prop("products.nextSku"), Some(&json!("ALPX26-04321")));

    // Beta's History holds no Alpha line: no "SKU digits: 5 → 7", nothing naming Alpha's id.
    let history = page_history(&app, &ben, "/beta/settings/company".to_owned()).await;
    let text = serde_json::to_string(&history).unwrap();
    assert!(!text.contains("SKU digits"), "{text}");
    assert!(
        history.iter().all(|entry| entry["recordId"] != json!(s.alpha.id)),
        "{text}"
    );

    Ok(())
}

#[laravel::test]
async fn the_sharing_note_carries_no_ids_or_patterns(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ben = manager_of(&s.beta, "Ben Bautista", "ben@settings.test").await?;
    // Alpha's pattern differs from Beta's but fills in the same prefix today.
    use_prefix(&s.alpha, "Q{year}-").await?;
    use_prefix(&s.beta, "Q2026-").await?;

    let response = app.get("/beta/settings/company").acting_as(&ben).await;
    let page = response.assert_ok().assert_inertia();
    let products = page.prop("products").cloned().expect("products");
    assert_eq!(products["sharedWith"], json!(["Alpha"]));
    let text = products.to_string();
    assert!(!text.contains("Q{year}-"), "Alpha's pattern leaked: {text}");

    Ok(())
}

#[laravel::test]
async fn the_sharing_note_compares_each_company_in_its_own_timezone(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    use_timezone(&s.beta, "UTC").await?;
    // 1 January 2027 in Manila, still 2026 in UTC: Alpha's P{yy} is P27, Beta's P26.
    app.travel_to(at("2026-12-31T20:00:00Z"));

    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("products.sharedWith"), Some(&json!([])));
    assert_eq!(page.prop("products.nextSku"), Some(&json!("P2700001")));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The `today` prop
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn today_turns_at_manila_midnight(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    for (now, today, next) in [
        ("2026-12-31T15:59:59Z", "2026-12-31", "P2600001"),
        ("2026-12-31T16:00:00Z", "2027-01-01", "P2700001"),
    ] {
        app.travel_to(at(now));
        let response = app.get("/alpha/settings/company").acting_as(&ana).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(page.prop("today"), Some(&json!(today)), "{now}");
        assert_eq!(page.prop("products.nextSku"), Some(&json!(next)), "{now}");
    }

    Ok(())
}

#[laravel::test]
async fn today_falls_back_to_utc_on_an_invalid_timezone(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    use_timezone(&s.alpha, "Not/AZone").await?;
    app.travel_to(at("2026-12-31T20:00:00Z"));

    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("today"), Some(&json!("2026-12-31")));
    assert_eq!(page.prop("products.nextSku"), Some(&json!("P2600001")));

    Ok(())
}

#[laravel::test]
async fn a_next_number_set_at_manila_new_year_goes_to_the_new_year(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    app.travel_to(at("2026-12-31T16:00:01Z"));

    save(&app, &ana, "alpha", json!({ "next_sku_number": 50 }))
        .await
        .assert_redirect();

    assert_eq!(numbering::peek_sku(&s.alpha).await?, "P2700050");
    app.travel_to(at("2026-12-31T15:00:00Z"));
    assert_eq!(
        numbering::peek_sku(&s.alpha).await?,
        "P2600001",
        "2026's counter untouched"
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Crafted bodies
// ---------------------------------------------------------------------------------------------

/// The status and the error fields of a crafted save.
async fn crafted(app: &Application, user: &User, body: Value) -> (u16, Vec<String>) {
    let response = save_raw(app, user, body).await;
    let status = response.status().as_u16();
    let fields = if status == 422 {
        response.json()["errors"]
            .as_object()
            .map(|errors| errors.keys().cloned().collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    (status, fields)
}

#[laravel::test]
async fn wrong_types_for_the_digits_are_refused_as_field_errors(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let before = all_logs().await?;

    for digits in [
        json!("x"),
        json!(""),
        json!(null),
        json!(1.5),
        json!(99_999),
        json!(-40_000),
        json!(true),
        json!([5]),
    ] {
        let (status, fields) = crafted(&app, &ana, json!({ "sku_prefix": "ALP-", "sku_padding": digits })).await;
        assert_eq!(status, 422, "{digits}");
        assert!(fields.contains(&"sku_padding".to_owned()), "{digits}: {fields:?}");
    }
    let (status, fields) = crafted(&app, &ana, json!({ "sku_prefix": "ALP-" })).await;
    assert_eq!(
        (status, fields),
        (422, vec!["sku_padding".to_owned()]),
        "missing digits"
    );

    assert_alpha_unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn wrong_types_for_the_next_number_are_refused_as_field_errors(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let before = all_logs().await?;

    for number in [
        json!("abc"),
        json!(""),
        json!(1.5),
        json!(1e12),
        json!(-5),
        json!(1_000_000_000_000_i64),
        json!(i64::MAX),
        json!("99999999999999999999999"),
        json!(true),
        json!({ "n": 5 }),
    ] {
        let (status, fields) = crafted(
            &app,
            &ana,
            json!({ "sku_prefix": "ALP-", "sku_padding": 5, "next_sku_number": number }),
        )
        .await;
        assert_eq!(status, 422, "{number}");
        assert!(fields.contains(&"next_sku_number".to_owned()), "{number}: {fields:?}");
    }

    assert_alpha_unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn numbers_sent_as_strings_are_read_as_numbers_or_refused(app: Application) -> laravel::Result<()> {
    // The page sends what the user typed when it isn't a whole number; a whole number as text
    // must not save something else.
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    let response = save_raw(
        &app,
        &ana,
        json!({ "sku_prefix": "ALP-", "sku_padding": "6", "next_sku_number": "500" }),
    )
    .await;
    let status = response.status().as_u16();
    let alpha = stored(&s.alpha).await?;
    if status == 422 {
        assert_eq!(alpha.sku_prefix, "P{yy}");
    } else {
        assert!(response.status().is_redirection(), "got {status}");
        assert_eq!((alpha.sku_prefix.as_str(), alpha.sku_padding), ("ALP-", 6));
        assert_eq!(numbering::peek_sku(&alpha).await?, "ALP-000500");
    }

    Ok(())
}

#[laravel::test]
async fn odd_prefixes_are_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let before = all_logs().await?;

    for prefix in [
        json!("ALP\u{0}-"),
        json!("\u{0}"),
        json!("ÄLP-"),
        json!("ALP-é"),
        json!("ＡＬＰ-"),
        json!("ALP１-"),
        json!(" "),
        json!("{YY}-"),
        json!("{yy"),
        json!("ALP-{yy}}"),
        json!("ALP-\u{200B}"),
        json!("AAAAAAAAAAAAAAAAAAAÄ"),
        json!("ABCDEFGHIJKLMNOPQRS{yy}"),
        json!(null),
        json!(5),
        json!(["ALP-"]),
    ] {
        let (status, fields) = crafted(&app, &ana, json!({ "sku_prefix": prefix, "sku_padding": 5 })).await;
        assert_eq!(status, 422, "{prefix}");
        assert!(fields.contains(&"sku_prefix".to_owned()), "{prefix}: {fields:?}");
    }
    let (status, fields) = crafted(&app, &ana, json!({ "sku_padding": 5 })).await;
    assert_eq!((status, fields), (422, vec!["sku_prefix".to_owned()]), "missing prefix");

    assert_alpha_unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn surrounding_whitespace_is_trimmed_not_saved(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    for (sent, kept) in [(" ALP- ", "ALP-"), ("BET-\n", "BET-"), ("\tGAM{yy}-", "GAM{yy}-")] {
        save(&app, &ana, "alpha", json!({ "sku_prefix": sent }))
            .await
            .assert_redirect();
        assert_eq!(stored(&s.alpha).await?.sku_prefix, kept, "{sent:?}");
    }

    Ok(())
}

#[laravel::test]
async fn a_twenty_character_pattern_is_the_longest_allowed(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    app.travel_to(at("2026-03-05T00:00:00Z"));
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    for pattern in ["ABCDEFGHIJKLMNOPQRS-", "ABCDEFGHIJKLM{year}-", "{yy}{yy}{yy}{yy}{yy}"] {
        assert_eq!(pattern.chars().count(), 20);
        save(&app, &ana, "alpha", json!({ "sku_prefix": pattern }))
            .await
            .assert_redirect();
        assert_eq!(stored(&s.alpha).await?.sku_prefix, pattern);
    }
    // A pattern without a letter fills in to digits only: still a working series.
    save(&app, &ana, "alpha", json!({ "sku_prefix": "{yy}{month}-" }))
        .await
        .assert_redirect();
    assert_eq!(numbering::peek_sku(&stored(&s.alpha).await?).await?, "2603-00001");

    Ok(())
}

#[laravel::test]
async fn extra_fields_cannot_reach_another_company_or_other_columns(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({
            "sku_prefix": "ALP-",
            "id": s.beta.id,
            "company_id": s.beta.id,
            "company": "beta",
            "code": "beta",
            "name": "Hacked",
            "is_active": false,
            "created_at": 0,
            "sku_sequences": { "prefix": "p26", "next_number": 9000 },
            "next_sku": "P2609000",
        }),
    )
    .await
    .assert_redirect();

    let alpha = stored(&s.alpha).await?;
    assert_eq!(
        (alpha.sku_prefix.as_str(), alpha.name.as_str(), alpha.code.as_str()),
        ("ALP-", "Alpha", "alpha")
    );
    assert!(alpha.is_active);
    let beta = stored(&s.beta).await?;
    assert_eq!((beta.sku_prefix.as_str(), beta.name.as_str()), ("P{yy}", "Beta"));
    assert_eq!(numbering::peek_sku(&beta).await?, "P2600001");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Saving, failing and history
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_refused_next_number_on_the_new_prefix_keeps_the_old_prefix(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    product(&s.alpha, "Existing", "ALP-26-00007").await?;
    let before = all_logs().await?;

    let response = save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "ALP-{yy}-", "next_sku_number": 5 }),
    )
    .await;
    response.assert_invalid(&["next_sku_number"]);
    assert_eq!(
        response.json()["errors"]["next_sku_number"][0],
        "ALP-26-00007 already exists. Pick 8 or more."
    );

    assert_alpha_unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn a_refused_next_number_on_the_shared_prefix_writes_nothing_in_beta(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    // Beta's product counts in the shared P26 series, so Alpha can't go below it.
    product(&s.beta, "Beta's", "P2600300").await?;
    let before = all_logs().await?;

    let response = save(&app, &ana, "alpha", json!({ "sku_padding": 6, "next_sku_number": 200 })).await;
    response.assert_invalid(&["next_sku_number"]);
    assert_eq!(
        response.json()["errors"]["next_sku_number"][0],
        "P2600300 already exists. Pick 301 or more."
    );
    assert_eq!(all_logs().await?, before);
    assert_eq!(stored(&s.alpha).await?.sku_padding, 5);
    assert_eq!(numbering::peek_sku(&s.beta).await?, "P2600301");

    Ok(())
}

#[laravel::test]
async fn a_refused_prefix_leaves_the_counter_alone(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let before = all_logs().await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "alp", "next_sku_number": 900 }),
    )
    .await
    .assert_invalid(&["sku_prefix"]);

    assert_alpha_unchanged(&s.alpha, before).await?;
    assert_eq!(numbering::peek_sku(&s.beta).await?, "P2600001");

    Ok(())
}

#[laravel::test]
async fn a_browser_save_that_fails_goes_back_with_the_errors(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let before = all_logs().await?;

    app.put("/alpha/settings/company")
        .acting_as(&ana)
        .from("/alpha/settings/company")
        .form([("sku_prefix", "alp"), ("sku_padding", "0")])
        .await
        .assert_redirect_back_with_errors(&["sku_prefix", "sku_padding"]);

    assert_alpha_unchanged(&s.alpha, before).await
}

#[laravel::test]
async fn the_same_values_with_an_existing_counter_write_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    save(&app, &ana, "alpha", json!({ "next_sku_number": 42 }))
        .await
        .assert_redirect();
    let before = all_logs().await?;

    // What the page sends after a reload: the prefix and digits as saved (and the next number,
    // were it sent anyway).
    save(&app, &ana, "alpha", json!({})).await.assert_redirect();
    save(&app, &ana, "alpha", json!({ "next_sku_number": 42 }))
        .await
        .assert_redirect();
    save(&app, &ana, "beta", json!({})).await.assert_forbidden();

    assert_eq!(all_logs().await?, before);
    assert_eq!(numbering::peek_sku(&s.alpha).await?, "P2600042");

    Ok(())
}

#[laravel::test]
async fn the_next_number_may_go_down_to_just_above_the_highest_sku(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    product(&s.alpha, "Existing", "P2600120").await?;

    save(&app, &ana, "alpha", json!({ "next_sku_number": 500 }))
        .await
        .assert_redirect();
    save(&app, &ana, "alpha", json!({ "next_sku_number": 121 }))
        .await
        .assert_redirect();

    assert_eq!(numbering::peek_sku(&s.alpha).await?, "P2600121");
    let logs = entries("company", s.alpha.id).await?;
    let last_two: Vec<_> = logs.iter().rev().take(2).rev().map(lines).collect();
    assert_eq!(
        last_two,
        vec![
            vec![line("Next SKU number", "121", "500")],
            vec![line("Next SKU number", "500", "121")]
        ]
    );

    Ok(())
}

#[laravel::test]
async fn the_highest_next_number_is_accepted(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    save(&app, &ana, "alpha", json!({ "next_sku_number": 999_999_999 }))
        .await
        .assert_redirect();

    let response = app.get("/alpha/settings/company").acting_as(&ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("products.nextSkuNumber"), Some(&json!(999_999_999)));
    assert_eq!(page.prop("products.nextSku"), Some(&json!("P26999999999")));

    Ok(())
}

#[laravel::test]
async fn every_sharing_company_gets_the_next_number_line(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let gamma = gamma().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let ben = manager_of(&s.beta, "Ben Bautista", "ben@settings.test").await?;

    save(&app, &ana, "alpha", json!({ "next_sku_number": 77 }))
        .await
        .assert_redirect();

    let alpha_log = entries("company", s.alpha.id).await?.pop().unwrap();
    let beta_log = entries("company", s.beta.id).await?.pop().unwrap();
    let gamma_log = entries("company", gamma.id).await?.pop().unwrap();
    for (log, company) in [(&alpha_log, &s.alpha), (&beta_log, &s.beta), (&gamma_log, &gamma)] {
        assert_eq!(lines(log), vec![line("Next SKU number", "1", "77")], "{}", company.name);
        assert_eq!(log.company_id, Some(company.id), "{}", company.name);
        assert_eq!(log.user_name, "Ana Reyes");
    }

    // Each lists in its own company's Audit log, and only there.
    let alpha_ids = audit_log_ids(&app, &ana, "alpha").await;
    let beta_ids = audit_log_ids(&app, &ben, "beta").await;
    assert!(alpha_ids.contains(&alpha_log.id));
    assert!(!alpha_ids.contains(&beta_log.id) && !alpha_ids.contains(&gamma_log.id));
    assert!(beta_ids.contains(&beta_log.id));
    assert!(!beta_ids.contains(&alpha_log.id) && !beta_ids.contains(&gamma_log.id));

    // And on Beta's own Settings → Company History.
    let history = page_history(&app, &ben, "/beta/settings/company".to_owned()).await;
    assert_eq!(history[0]["changes"][0]["field"], "Next SKU number");
    assert_eq!(history[0]["changes"][0]["new"], "77");

    Ok(())
}

#[laravel::test]
async fn prefix_and_digits_lines_stay_in_the_editing_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let beta_before = entries("company", s.beta.id).await?.len();

    // Digits only, on the shared P{yy}: Beta's next SKU text doesn't change, so no Beta line.
    save(&app, &ana, "alpha", json!({ "sku_padding": 3 }))
        .await
        .assert_redirect();
    assert_eq!(entries("company", s.beta.id).await?.len(), beta_before);
    assert_eq!(
        lines(&entries("company", s.alpha.id).await?.pop().unwrap()),
        vec![line("SKU digits", "5", "3")]
    );

    Ok(())
}

#[laravel::test]
async fn switching_to_a_pattern_beta_uses_and_setting_the_number_tells_beta(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    use_prefix(&s.alpha, "ALP-{yy}-").await?;
    use_prefix(&s.beta, "SHR-{yy}-").await?;
    let beta_before = entries("company", s.beta.id).await?.len();

    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "SHR-{year}-", "next_sku_number": 30 }),
    )
    .await
    .assert_redirect();
    // SHR-{year}- fills in SHR-2026-, not Beta's SHR-26-: not shared, Beta writes nothing.
    assert_eq!(entries("company", s.beta.id).await?.len(), beta_before);

    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "SHR-{yy}-", "next_sku_number": 40 }),
    )
    .await
    .assert_redirect();
    let beta_logs = entries("company", s.beta.id).await?;
    assert_eq!(beta_logs.len(), beta_before + 1);
    assert_eq!(
        lines(beta_logs.last().unwrap()),
        vec![line("Next SKU number", "1", "40")]
    );
    assert_eq!(numbering::peek_sku(&stored(&s.beta).await?).await?, "SHR-26-00040");

    Ok(())
}

#[laravel::test]
async fn two_saves_at_once_both_land_one_after_the_other(app: Application) -> laravel::Result<()> {
    // One test connection: this shows the two saves don't break each other, not that the second
    // waits on the company lock (that needs a real database).
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;
    let before = entries("company", s.alpha.id).await?.len();

    let first = app
        .put("/alpha/settings/company")
        .acting_as(&ana)
        .json(form(json!({ "sku_padding": 6, "next_sku_number": 100 })));
    let second = app
        .put("/alpha/settings/company")
        .acting_as(&ana)
        .json(form(json!({ "sku_padding": 7, "next_sku_number": 200 })));
    let first = laravel::task::spawn(async move { first.await.status().as_u16() });
    let second = laravel::task::spawn(async move { second.await.status().as_u16() });
    let statuses = (first.await?, second.await?);
    assert!(statuses.0 < 400 && statuses.1 < 400, "{statuses:?}");

    let alpha = stored(&s.alpha).await?;
    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 2, "one entry per save");
    // Whichever saved last, the stored digits and counter come from the same save.
    let expected = if alpha.sku_padding == 6 {
        "P26000100"
    } else {
        "P260000200"
    };
    assert_eq!(numbering::peek_sku(&alpha).await?, expected);

    Ok(())
}

#[laravel::test]
async fn nothing_sensitive_or_unrelated_is_logged(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    mid_2026(&app);
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@settings.test").await?;

    save(
        &app,
        &ana,
        "alpha",
        json!({ "sku_prefix": "ALP-", "name": "Renamed", "currency": "USD", "next_sku_number": 9 }),
    )
    .await
    .assert_redirect();

    let log = entries("company", s.alpha.id).await?.pop().unwrap();
    let fields: Vec<String> = lines(&log).into_iter().map(|(field, ..)| field).collect();
    assert_eq!(fields, vec!["SKU prefix", "Next SKU number"]);
    assert_eq!(log.record_type, "company");

    Ok(())
}

#[laravel::test]
async fn a_member_with_settings_view_in_beta_only_cannot_open_alpha(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let viewer = member_in(&s.beta, "Bo Beta", "bo@beta.test", &[access::ADMINISTRATOR]).await?;

    app.get("/alpha/settings/company")
        .acting_as(&viewer)
        .await
        .assert_forbidden();
    app.get("/beta/settings/company").acting_as(&viewer).await.assert_ok();

    Ok(())
}
