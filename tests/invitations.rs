mod support;

use std::sync::Mutex;

use app::http::handlers::invitations;
use app::mail::CompanyInvitation;
use app::models::{AuditLog, Company, Invitation, User};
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
async fn inviting_an_existing_account_sends_an_invitation_without_adding_them(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let s = two_companies().await?;
    let admin = User::factory().super_admin().create().await?;

    // An existing account and a new email get the same answer, without the person's name.
    for email in [s.beta_user.email.as_str(), "new@example.com"] {
        app.post("/alpha/settings/users")
            .acting_as(&admin)
            .from("/alpha/settings/users")
            .form([("email", email)])
            .follow_redirects()
            .await
            .assert_ok()
            .assert_inertia()
            .flash("toast", format!("Invitation sent to {email}."));
    }

    mail.assert_queued_where::<CompanyInvitation>(|queued| {
        queued.has_to(s.beta_user.email.as_str()) && queued.mailable().url.contains("signature=")
    });
    mail.assert_queued_times::<CompanyInvitation>(2);
    assert_eq!(Invitation::query().count().await?, 2);
    app.get("/alpha/dashboard")
        .acting_as(&s.beta_user)
        .await
        .assert_forbidden();

    // Someone already in the company can't be invited again.
    app.post("/alpha/settings/users")
        .acting_as(&admin)
        .from("/alpha/settings/users")
        .form([("email", s.alpha_user.email.as_str())])
        .await
        .assert_redirect_back_with_errors(&["email"]);

    Ok(())
}

#[laravel::test]
async fn an_existing_account_must_log_in_to_accept(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (_, link) = open_invitation(&s.alpha, &s.beta_user.email).await?;

    let login_url = Mutex::new(String::new());
    app.get(&link)
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/AcceptInvitation")
        .equals("hasAccount", true)
        .equals("state", "log_in")
        .satisfies("loginUrl", |url: String| {
            *login_url.lock().unwrap() = url;
            true
        });
    let login_link = path_of(login_url.into_inner().unwrap());

    // A guest can't accept for the account.
    app.post(&link).form([("name", "x")]).await.assert_redirect();
    app.get("/alpha/dashboard")
        .acting_as(&s.beta_user)
        .await
        .assert_forbidden();

    // "Log in to accept" goes to the login page and comes back to the invitation afterwards.
    let to_login = app.get(&login_link).await;
    to_login.assert_redirect_to("/login");
    let logged_in = app
        .post("/login")
        .with_cookies_from(&to_login)
        .form([("email", s.beta_user.email.as_str()), ("password", "password")])
        .await;
    logged_in.assert_redirect_contains(&login_link[..login_link.find('?').unwrap()]);
    app.get(&login_link)
        .acting_as(&s.beta_user)
        .await
        .assert_redirect_contains(&link[..link.find('?').unwrap()]);

    Ok(())
}

#[laravel::test]
async fn the_invited_account_accepts_while_logged_in(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (_, link) = open_invitation(&s.alpha, &s.beta_user.email).await?;

    app.get(&link)
        .acting_as(&s.beta_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("state", "accept");

    app.post(&link)
        .acting_as(&s.beta_user)
        .header("x-request-id", "req-accept-existing")
        .with_ip([198, 51, 100, 20])
        .form([("name", "")])
        .await
        .assert_redirect_to("/alpha/dashboard");

    app.get("/alpha/dashboard").acting_as(&s.beta_user).await.assert_ok();
    let joined = AuditLog::query()
        .filter(AuditLog::event.eq("user.joined") & AuditLog::record_id.eq(s.beta_user.id))
        .first_or_fail()
        .await?;
    assert_eq!(joined.company_id, Some(s.alpha.id));
    assert_eq!(joined.user_id, Some(s.beta_user.id));
    assert_eq!(joined.request_id.as_deref(), Some("req-accept-existing"));
    assert_eq!(joined.ip, Some("198.51.100.20".parse().unwrap()));

    // The link is used up.
    app.post(&link)
        .acting_as(&s.beta_user)
        .form([("name", "")])
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn another_account_cannot_accept(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (_, link) = open_invitation(&s.alpha, &s.beta_user.email).await?;
    let other = User::factory().create().await?;

    app.get(&link)
        .acting_as(&other)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("state", "wrong_account");

    app.post(&link)
        .acting_as(&other)
        .form([("name", "")])
        .await
        .assert_forbidden();
    app.get("/alpha/dashboard")
        .acting_as(&s.beta_user)
        .await
        .assert_forbidden();
    app.get("/alpha/dashboard").acting_as(&other).await.assert_forbidden();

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
        .equals("hasAccount", false)
        .equals("state", "new");

    app.post(&link)
        .form([
            ("name", "New Person"),
            ("password", "a-good-password"),
            ("password_confirmation", "a-good-password"),
        ])
        .await
        .assert_redirect_to("/alpha/dashboard")
        .assert_authenticated();

    let user = User::query()
        .filter(User::email.eq("new@example.com"))
        .first()
        .await?
        .expect("user");
    app.get("/")
        .acting_as(&user)
        .await
        .assert_redirect_to("/alpha/dashboard");
    app.get("/beta/dashboard").acting_as(&user).await.assert_forbidden();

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
    app.get(format!("/invitations/{}/login", invitation.id))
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

#[laravel::test]
async fn a_new_account_invitation_does_not_replace_a_logged_in_session(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (_, link) = open_invitation(&s.alpha, "new@example.com").await?;

    app.get(&link)
        .acting_as(&s.beta_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("hasAccount", false)
        .equals("state", "wrong_account");

    app.post(&link)
        .acting_as(&s.beta_user)
        .form([
            ("name", "New Person"),
            ("password", "a-good-password"),
            ("password_confirmation", "a-good-password"),
        ])
        .await
        .assert_forbidden();

    assert!(
        User::query()
            .filter(User::email.eq("new@example.com"))
            .first()
            .await?
            .is_none()
    );
    app.get("/alpha/dashboard")
        .acting_as(&s.beta_user)
        .await
        .assert_forbidden();

    Ok(())
}
