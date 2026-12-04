mod support;

use app::http::handlers::invitations;
use app::mail::CompanyInvitation;
use app::models::{Company, Invitation, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::{mail, url};
use support::{put_in_groups, two_companies};

fn path_of(signed: String) -> String {
    let start = signed.find("/invitations/").expect("invitation path");
    signed[start..].to_owned()
}

async fn open_invitation(company: &Company, email: &str) -> laravel::Result<(Invitation, String)> {
    let invitation = create!(Invitation {
        company: company,
        email: email,
        expires_at: laravel::now().plus(7.days()),
    })
    .await?;
    let link = path_of(url::temporary_signed_route(invitations::show, 7.days(), &invitation)?);

    Ok((invitation, link))
}

#[laravel::test]
async fn inviting_needs_users_manage(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    let s = two_companies().await?;

    app.post("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .form([("email", "new@example.com")])
        .await
        .assert_forbidden();

    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;

    app.post("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .from("/alpha/settings/users")
        .form([("email", "new@example.com")])
        .await
        .assert_redirect_back_without_errors();

    Ok(())
}

#[laravel::test]
async fn inviting_a_new_email_sends_a_signed_link(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    two_companies().await?;
    let admin = User::factory().super_admin().create().await?;

    app.post("/alpha/settings/users")
        .acting_as(&admin)
        .from("/alpha/settings/users")
        .form([("email", "New@Example.com")])
        .await
        .assert_redirect_back_without_errors();

    mail.assert_queued_where::<CompanyInvitation>(|queued| {
        queued.has_to("new@example.com")
            && queued.mailable().company_name == "Alpha"
            && queued.mailable().url.contains("signature=")
    });
    assert_eq!(Invitation::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn inviting_an_existing_user_adds_them_right_away(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let s = two_companies().await?;
    let admin = User::factory().super_admin().create().await?;

    app.post("/alpha/settings/users")
        .acting_as(&admin)
        .from("/alpha/settings/users")
        .form([("email", s.beta_user.email.as_str())])
        .await
        .assert_redirect_back_without_errors();

    app.get("/alpha").acting_as(&s.beta_user).await.assert_ok();
    mail.assert_queued_times::<CompanyInvitation>(0);

    app.post("/alpha/settings/users")
        .acting_as(&admin)
        .from("/alpha/settings/users")
        .form([("email", s.beta_user.email.as_str())])
        .await
        .assert_redirect_back_with_errors(&["email"]);

    Ok(())
}

#[laravel::test]
async fn accepting_creates_the_account_and_logs_in(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (_, link) = open_invitation(&s.alpha, "new@example.com").await?;

    app.get(&link)
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/AcceptInvitation")
        .equals("hasAccount", false);

    app.post(&link)
        .form([
            ("name", "New Person"),
            ("password", "a-good-password"),
            ("password_confirmation", "a-good-password"),
        ])
        .await
        .assert_redirect_to("/alpha")
        .assert_authenticated();

    let user = User::query()
        .filter(User::email.eq("new@example.com"))
        .first()
        .await?
        .expect("user");
    app.get("/").acting_as(&user).await.assert_redirect_to("/alpha");
    app.get("/beta").acting_as(&user).await.assert_forbidden();

    app.post(&link)
        .form([
            ("name", "Again"),
            ("password", "a-good-password"),
            ("password_confirmation", "a-good-password"),
        ])
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn a_new_account_needs_a_name_and_password(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (_, link) = open_invitation(&s.alpha, "new@example.com").await?;

    app.post(&link)
        .from(&link)
        .form([("name", "")])
        .await
        .assert_redirect_back_with_errors(&["name"]);

    Ok(())
}

#[laravel::test]
async fn tampered_or_unsigned_links_are_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (invitation, link) = open_invitation(&s.alpha, "new@example.com").await?;

    app.get(format!("/invitations/{}", invitation.id))
        .await
        .assert_forbidden();
    app.get(link.replace(&format!("/invitations/{}", invitation.id), "/invitations/999"))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn expired_links_are_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (_, link) = open_invitation(&s.alpha, "new@example.com").await?;

    app.travel(8.days());

    app.get(&link).await.assert_forbidden();

    Ok(())
}
