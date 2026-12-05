mod support;

use app::models::{Company, Invitation, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use support::{assert_cannot_reach, put_in_groups, two_companies};

#[laravel::test]
async fn home_redirects_to_the_default_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    app.get("/")
        .acting_as(&s.alpha_user)
        .await
        .assert_redirect_to("/alpha/dashboard");

    Ok(())
}

#[laravel::test]
async fn a_user_without_a_company_sees_the_no_company_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("NoCompany");

    Ok(())
}

#[laravel::test]
async fn members_see_their_company_dashboard(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    app.get("/alpha/dashboard")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Dashboard")
        .equals("company.code", "alpha")
        .equals("currentCompanyId", s.alpha.id)
        .has_count("companies", 1);

    Ok(())
}

#[laravel::test]
async fn non_members_are_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    app.get("/beta/dashboard")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    app.get("/beta/settings/users")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    app.post("/beta/settings/users")
        .acting_as(&s.alpha_user)
        .form([("email", "x@example.com")])
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn guests_are_sent_to_login_from_company_pages(app: Application) -> laravel::Result<()> {
    two_companies().await?;

    app.get("/alpha/dashboard").await.assert_redirect_to("/login");
    app.get("/alpha/settings/users").await.assert_redirect_to("/login");

    Ok(())
}

#[laravel::test]
async fn a_bare_company_code_is_not_a_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    app.get("/alpha").await.assert_not_found();
    app.get("/alpha").acting_as(&s.alpha_user).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn unknown_and_inactive_companies_return_404(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut alpha = s.alpha;
    laravel::model::update!(alpha { is_active: false }).await?;

    app.get("/nope/dashboard")
        .acting_as(&s.alpha_user)
        .await
        .assert_not_found();
    app.get("/alpha/dashboard")
        .acting_as(&s.alpha_user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_user_in_two_companies_switches_between_them(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    s.beta.users().attach(&s.alpha_user).await?;

    for (code, id) in [("alpha", s.alpha.id), ("beta", s.beta.id)] {
        app.get(format!("/{code}/dashboard"))
            .acting_as(&s.alpha_user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("company.code", code)
            .equals("currentCompanyId", id)
            .has_count("companies", 2);
    }

    Ok(())
}

#[laravel::test]
async fn super_admins_can_open_any_company(app: Application) -> laravel::Result<()> {
    two_companies().await?;
    let admin = User::factory().super_admin().create().await?;

    app.get("/beta/dashboard").acting_as(&admin).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn members_pages_only_show_their_own_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    create!(Invitation {
        company: &s.beta,
        email: "secret@beta.test",
        expires_at: laravel::now().plus(7.days()),
    })
    .await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;

    app.get("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("users.data", 1)
        .equals("users.data.0.email", s.alpha_user.email.as_str())
        .has_count("invitations", 0);

    assert_cannot_reach(&app, &s.alpha_user, "/beta/settings/users").await;

    Ok(())
}

#[laravel::test]
async fn company_codes_must_be_url_slugs(_app: Application) -> laravel::Result<()> {
    for code in ["favicon.ico", "Alpha", "al pha", "a/b", "-alpha", "alpha-", ""] {
        let created = create!(Company::factory() { code: code }).await;
        assert!(created.is_err(), "code {code:?} was accepted");
    }

    create!(Company::factory() { code: "north-2" }).await?;

    Ok(())
}
