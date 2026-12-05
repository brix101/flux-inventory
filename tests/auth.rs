mod support;

use app::access::ADMINISTRATOR;
use app::models::User;
use laravel::auth::ResetPasswordEmail;
use laravel::mail;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use support::{join, put_in_groups, two_companies};

#[laravel::test]
async fn guests_are_sent_to_the_login_page(app: Application) {
    app.get("/").await.assert_redirect_to("/login");
}

#[laravel::test]
async fn the_login_page_renders(app: Application) {
    app.get("/login")
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/Login");
}

#[laravel::test]
async fn users_can_log_in_and_out(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "ana@example.com" }).await?;

    app.post("/login")
        .form([("email", "Ana@Example.com"), ("password", "password")])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&user);

    app.post("/logout")
        .acting_as(&user)
        .await
        .assert_redirect_to("/login")
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn top_level_public_files_are_served_to_guests(app: Application) {
    app.get("/favicon.ico")
        .await
        .assert_ok()
        .assert_header("content-type", "image/x-icon");
}

#[laravel::test]
async fn a_favicon_fetched_before_login_is_not_where_login_lands(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "ana@example.com" }).await?;

    let login_page = app.get("/login").await;
    let favicon = app.get("/favicon.ico").with_cookies_from(&login_page).await;
    favicon.assert_ok();

    app.post("/login")
        .with_cookies_from(&login_page)
        .with_cookies_from(&favicon)
        .form([("email", "ana@example.com"), ("password", "password")])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&user);

    Ok(())
}

#[laravel::test]
async fn a_wrong_password_is_rejected(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "ana@example.com" }).await?;

    app.post("/login")
        .from("/login")
        .form([("email", "ana@example.com"), ("password", "wrong")])
        .await
        .assert_redirect_back_with_errors(&["email"])
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn login_is_throttled_after_five_failures(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "ana@example.com" }).await?;

    for _ in 0..5 {
        app.post("/login")
            .from("/login")
            .form([("email", "ana@example.com"), ("password", "wrong")])
            .await
            .assert_redirect_back_with_errors(&["email"]);
    }

    app.post("/login")
        .from("/login")
        .form([("email", "ana@example.com"), ("password", "password")])
        .await
        .assert_status(429)
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn users_can_reset_their_password(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let user = create!(User::factory() { email: "ana@example.com" }).await?;

    app.post("/forgot-password")
        .from("/forgot-password")
        .form([("email", "ana@example.com")])
        .await
        .assert_redirect_back();

    let emails = mail.queued::<ResetPasswordEmail>();
    let token = &emails[0].mailable().token;

    app.post("/reset-password")
        .form([
            ("token", token.as_str()),
            ("email", "ana@example.com"),
            ("password", "a-new-password"),
            ("password_confirmation", "a-new-password"),
        ])
        .await
        .assert_redirect_to("/login");

    app.post("/login")
        .form([("email", "ana@example.com"), ("password", "a-new-password")])
        .await
        .assert_authenticated_as(&user);

    Ok(())
}

/// The admin's session after logging in, opening Beta's audit log and logging out: what the
/// browser holds when the next person logs in at the same computer.
/// Also returns the page's asset version, which an Inertia visit sends back.
async fn admin_logged_out_of_the_audit_log(app: &Application, admin: &User) -> (TestResponse, String) {
    let logged_in = app
        .post("/login")
        .form([("email", admin.email.as_str()), ("password", "password")])
        .await;
    logged_in.assert_authenticated_as(admin);
    let audit = app.get("/beta/settings/audit").with_cookies_from(&logged_in).await;
    audit.assert_ok();
    let html = audit.text();
    let version = html
        .split_once(r#""version":""#)
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(version, _)| version.to_owned())
        .expect("the page has an asset version");
    let logged_out = app.post("/logout").with_cookies_from(&audit).await;
    logged_out.assert_redirect_to("/login").assert_guest();
    (logged_out, version)
}

#[laravel::test]
async fn the_old_page_reloading_after_logout_is_not_where_the_next_login_lands(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.beta, &s.beta_user, &[ADMINISTRATOR]).await?;
    let dana = s.alpha_user;
    join(&s.beta, &dana).await?;

    // The audit page, still open, sends a request as a guest: a visit (the Back button after a
    // cleared history, or the dev server's reload), a partial reload or a prefetch.
    let visits: [&[(&str, &str)]; 3] = [
        &[],
        &[
            ("x-inertia-partial-component", "settings/audit/Index"),
            ("x-inertia-partial-data", "entries"),
        ],
        &[("purpose", "prefetch")],
    ];
    for extra in visits {
        let (logged_out, version) = admin_logged_out_of_the_audit_log(&app, &s.beta_user).await;

        let mut visit = app
            .get("/beta/settings/audit")
            .with_cookies_from(&logged_out)
            .header("x-inertia", "true")
            .header("x-inertia-version", &version)
            .header("x-requested-with", "XMLHttpRequest");
        for (name, value) in extra {
            visit = visit.header(name, value);
        }
        let visit = visit.await;
        visit.assert_redirect_to("/login");

        let login_page = app.get("/login").with_cookies_from(&visit).await;
        app.post("/login")
            .with_cookies_from(&login_page)
            .form([("email", dana.email.as_str()), ("password", "password")])
            .await
            .assert_redirect_to("/")
            .assert_authenticated_as(&dana);
    }
    app.get("/")
        .acting_as(&dana)
        .await
        .assert_redirect_to("/alpha/dashboard");

    Ok(())
}

#[laravel::test]
async fn logging_out_forgets_the_page_to_return_to(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.beta, &s.beta_user, &[ADMINISTRATOR]).await?;

    // A guest opens the audit log in full, so the session remembers it...
    let visit = app.get("/beta/settings/audit").await;
    visit.assert_redirect_to("/login");

    // ...then someone logs in and out on that session without the remembered page being used.
    let logged_out = app
        .post("/logout")
        .with_cookies_from(&visit)
        .acting_as(&s.beta_user)
        .await;
    logged_out.assert_redirect_to("/login");

    app.post("/login")
        .with_cookies_from(&logged_out)
        .form([("email", s.alpha_user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&s.alpha_user);

    Ok(())
}

#[laravel::test]
async fn a_page_opened_in_full_before_login_is_where_login_lands(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.beta, &s.beta_user, &[ADMINISTRATOR]).await?;

    let visit = app.get("/beta/settings/audit").await;
    visit.assert_redirect_to("/login");

    app.post("/login")
        .with_cookies_from(&visit)
        .form([("email", s.beta_user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_contains("/beta/settings/audit")
        .assert_authenticated_as(&s.beta_user);

    Ok(())
}
