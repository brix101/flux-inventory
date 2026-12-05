mod support;

use app::PAGE_EXPIRED;
use app::access::ADMINISTRATOR;
use app::models::{Invitation, User};
use laravel::model::update;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{join, put_in_groups, two_companies};

/// The `currency` and `timezone` of the shared company entry the page marks as current.
fn current_company_settings(companies: &[Value], current_id: i64) -> (String, String) {
    let current = companies
        .iter()
        .find(|company| company["id"] == current_id)
        .expect("the current company is in the shared companies");

    (
        current["currency"].as_str().unwrap_or_default().to_string(),
        current["timezone"].as_str().unwrap_or_default().to_string(),
    )
}

#[laravel::test]
async fn shared_props_carry_the_current_companys_currency_and_timezone(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut beta = s.beta.clone();
    update!(beta {
        currency: "USD",
        timezone: "America/New_York"
    })
    .await?;
    join(&beta, &s.alpha_user).await?;

    for (code, id, currency, timezone) in [
        ("alpha", s.alpha.id, "PHP", "Asia/Manila"),
        ("beta", beta.id, "USD", "America/New_York"),
    ] {
        app.get(format!("/{code}/dashboard"))
            .acting_as(&s.alpha_user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("currentCompanyId", id)
            .satisfies("companies", |companies: Vec<Value>| {
                current_company_settings(&companies, id) == (currency.to_string(), timezone.to_string())
            });
    }

    Ok(())
}

#[laravel::test]
async fn an_unknown_url_renders_the_error_page_with_404(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    app.get("/alpha/no-such-page")
        .acting_as(&s.alpha_user)
        .await
        .assert_not_found()
        .assert_inertia()
        .component("Error")
        .equals("error.status", 404);

    Ok(())
}

#[laravel::test]
async fn another_companys_page_renders_the_error_page_with_403(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    app.get("/beta/dashboard")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden()
        .assert_inertia()
        .component("Error")
        .equals("error.status", 403);

    Ok(())
}

#[laravel::test]
async fn a_member_without_users_view_gets_403_on_users(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let carl = User::factory().create().await?;
    join(&s.alpha, &carl).await?;
    put_in_groups(&s.alpha, &carl, &["sales_all", "inventory_user"]).await?;

    app.get("/alpha/dashboard")
        .acting_as(&carl)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("auth.permissions", |permissions: Vec<String>| {
            !permissions.iter().any(|name| name == "users:view")
        });
    app.get("/alpha/settings/users")
        .acting_as(&carl)
        .await
        .assert_forbidden()
        .assert_inertia()
        .component("Error")
        .equals("error.status", 403);

    put_in_groups(&s.alpha, &carl, &[ADMINISTRATOR]).await?;
    app.get("/alpha/settings/users").acting_as(&carl).await.assert_ok();

    Ok(())
}

// --- Tester: shared props on error pages and for super admins -------------------------------

#[laravel::test]
async fn error_pages_still_carry_the_shared_props(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    // A 404 inside a company the user belongs to: the shell can still show the company.
    app.get("/alpha/nope")
        .acting_as(&s.alpha_user)
        .await
        .assert_not_found()
        .assert_inertia()
        .component("Error")
        .equals("currentCompanyId", s.alpha.id)
        .equals("auth.user.id", s.alpha_user.id)
        .has_count("companies", 1);

    // A 403 on another company: that company is never named in the props.
    app.get("/beta/settings/users")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden()
        .assert_inertia()
        .component("Error")
        .equals("currentCompanyId", Value::Null)
        .satisfies("companies", |companies: Vec<Value>| {
            companies.iter().all(|company| company["id"] != s.beta.id)
        })
        .equals("auth.permissions", Value::Array(vec![]));

    // A company code that doesn't exist.
    let response = app.get("/no-such-company/dashboard").acting_as(&s.alpha_user).await;
    let status = response.status().as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    response.assert_inertia().component("Error");

    Ok(())
}

#[laravel::test]
async fn a_guest_on_an_unknown_url_gets_the_error_page_without_a_company(app: Application) -> laravel::Result<()> {
    two_companies().await?;

    app.get("/no-such-page")
        .await
        .assert_not_found()
        .assert_inertia()
        .component("Error")
        .equals("auth.user", Value::Null)
        .has_count("companies", 0)
        .equals("currentCompanyId", Value::Null);

    Ok(())
}

#[laravel::test]
async fn a_super_admin_gets_the_currency_and_timezone_of_any_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut beta = s.beta.clone();
    update!(beta {
        currency: "USD",
        timezone: "America/New_York"
    })
    .await?;
    let root = laravel::model::create!(User::factory() { name: "Root", is_super_admin: true }).await?;

    app.get("/beta/dashboard")
        .acting_as(&root)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("currentCompanyId", beta.id)
        .satisfies("companies", |companies: Vec<Value>| {
            current_company_settings(&companies, beta.id) == ("USD".to_string(), "America/New_York".to_string())
        });

    Ok(())
}

#[laravel::test]
async fn a_member_of_both_companies_gets_only_betas_permissions_on_beta(app: Application) -> laravel::Result<()> {
    // Like the seeded ana: Administrator in Alpha, no Settings access in Beta.
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &[ADMINISTRATOR]).await?;
    join(&s.beta, &s.alpha_user).await?;
    put_in_groups(&s.beta, &s.alpha_user, &["inventory_user"]).await?;

    app.get("/beta/dashboard")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("auth.permissions", |permissions: Vec<String>| {
            !permissions
                .iter()
                .any(|name| name == "users:view" || name == "roles:manage")
        });
    for url in ["/beta/settings/users", "/beta/settings/groups", "/beta/settings/audit"] {
        app.get(url)
            .acting_as(&s.alpha_user)
            .await
            .assert_forbidden()
            .assert_inertia()
            .component("Error");
    }

    Ok(())
}

#[laravel::test]
async fn an_expired_inertia_form_goes_back_with_a_notice(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &[ADMINISTRATOR]).await?;
    let _mail = laravel::mail::fake();

    // A failed CSRF check (no token, a cross-site request) on an Inertia visit: back to the form
    // with `303`, so the browser follows with a GET even after a PUT or DELETE.
    app.post("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .from("/alpha/settings/users")
        .header("sec-fetch-site", "cross-site")
        .header("x-inertia", "true")
        .form([("email", "new@flux.test")])
        .await
        .assert_status(303)
        .assert_redirect_to("/alpha/settings/users")
        .assert_session_has("status", PAGE_EXPIRED);

    // Nothing was saved, and the form page shows the notice (as `props.status`).
    assert_eq!(Invitation::query().count().await?, 0);
    app.get("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .with_session(serde_json::json!({ "status": PAGE_EXPIRED }))
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/users/Index")
        .equals("status", PAGE_EXPIRED);

    Ok(())
}

#[laravel::test]
async fn an_expired_form_outside_inertia_still_gets_419(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &[ADMINISTRATOR]).await?;

    // A plain cross-site form post (not an Inertia visit) and a JSON client keep the 419.
    app.post("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .header("sec-fetch-site", "cross-site")
        .form([("email", "new@flux.test")])
        .await
        .assert_status(419);
    app.post("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .header("sec-fetch-site", "cross-site")
        .json(serde_json::json!({ "email": "new@flux.test" }))
        .await
        .assert_status(419);

    Ok(())
}

fn app_without_debug() -> Application {
    app::testing::configure().with_env("APP_DEBUG", "false").create()
}

#[laravel::test(app = app_without_debug)]
async fn a_server_error_renders_the_error_page_with_500(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &[ADMINISTRATOR]).await?;
    // Break the Users page's invitations query (rolled back with the test's transaction).
    laravel::db::query!("ALTER TABLE invitations RENAME TO invitations_gone")
        .statement()
        .await?;

    app.get("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .await
        .assert_status(500)
        .assert_inertia()
        .component("Error")
        .equals("error.status", 500)
        .equals("error.message", "Server Error");

    Ok(())
}
