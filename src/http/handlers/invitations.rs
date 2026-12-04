use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::http::RequestId;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::url;
use laravel::validation::{ValidRequest, invalid};
use serde::Serialize;

use crate::access;
use crate::audit;
use crate::http::handlers::{dashboard, invitation_logins};
use crate::models::{Company, Invitation, User};

#[laravel::input]
#[validate(anyone)]
pub struct AcceptInvitation {
    #[validate(max_length(255))]
    name: Option<String>,
    #[validate(password, confirmed)]
    password: Option<Password>,
}

/// What the accept page offers the visitor.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum AcceptState {
    /// No account has this email yet: set one up.
    New,
    /// The account exists and nobody is logged in: log in as it first.
    LogIn,
    /// Logged in as the invited account.
    Accept,
    /// Logged in as someone else (or as anyone, for an email without an account yet).
    WrongAccount,
}

pub async fn show(auth: Auth<User>, invitation: Invitation) -> laravel::Result<Page> {
    let company = Company::query().find_or_fail(invitation.company_id).await?;

    if !invitation.is_open() {
        return Ok(inertia::render(
            "auth/InvitationExpired",
            props! { "companyName" => company.name },
        ));
    }

    let account = User::query().filter(User::email.eq(&invitation.email)).first().await?;
    let current = auth.user().await?;
    let state = match (&account, &current) {
        (None, None) => AcceptState::New,
        (Some(_), None) => AcceptState::LogIn,
        (Some(account), Some(current)) if account.id == current.id => AcceptState::Accept,
        (_, Some(_)) => AcceptState::WrongAccount,
    };
    let login_url = match state {
        AcceptState::LogIn => Some(log_in_link(&invitation)?),
        _ => None,
    };

    Ok(inertia::render(
        "auth/AcceptInvitation",
        props! {
            "email" => invitation.email,
            "companyName" => company.name,
            "hasAccount" => account.is_some(),
            "state" => state,
            "loginUrl" => login_url,
        },
    ))
}

pub async fn update(
    auth: Auth<User>,
    invitation: Invitation,
    request_id: RequestId,
    form: ValidRequest<AcceptInvitation>,
) -> laravel::Result<Redirect> {
    laravel::abort_unless(invitation.is_open(), 403)?;
    // This route is outside `record_audit_actor`, so record the request details here.
    audit::set_request(request_id.to_string(), form.request().ip());

    let company = Company::query().find_or_fail(invitation.company_id).await?;

    if let Some(account) = User::query().filter(User::email.eq(&invitation.email)).first().await? {
        // An existing account accepts only while logged in as itself.
        let Some(current) = auth.user().await? else {
            return Ok(Redirect::to(log_in_link(&invitation)?));
        };
        laravel::abort_unless(current.id == account.id, 403)?;
        audit::act_as(&current);

        audit::transaction(async || join(&company, &current, false, invitation).await).await?;
        inertia::flash("toast", format!("You now have access to {}.", company.name))?;

        return Ok(redirect!(dashboard::show, &company));
    }

    // Accepting would log in as the new account, so it never replaces someone else's session.
    laravel::abort_if(auth.check().await?, 403)?;

    let (name, password) = match (form.name.as_deref(), &form.password) {
        (None | Some(""), _) => invalid!(name => "Enter your name."),
        (_, None) => invalid!(password => "Choose a password."),
        (Some(name), Some(password)) => (name, password),
    };

    let user = audit::transaction(async || {
        let user = create!(User {
            name: name,
            email: &invitation.email,
            password: password,
        })
        .await?;
        // Nobody is logged in yet: the new account is the one acting.
        audit::act_as(&user);
        join(&company, &user, true, invitation).await?;
        Ok(user)
    })
    .await?;

    auth.login(&user).await?;

    Ok(redirect!(dashboard::show, &company))
}

/// Makes the user a member, unless they already are, and marks the invitation used.
async fn join(company: &Company, user: &User, is_default: bool, mut invitation: Invitation) -> laravel::Result<()> {
    let is_member = company.users().query().filter(User::id.eq(user.id)).exists().await?;
    if !is_member {
        access::add_member(company, user, is_default).await?;
    }
    update!(invitation {
        accepted_at: laravel::now()
    })
    .await?;
    Ok(())
}

/// The signed link to this invitation, valid as long as the invitation.
pub fn link(invitation: &Invitation) -> laravel::Result<String> {
    url::temporary_signed_route(show, invitation.expires_at, invitation)
}

fn log_in_link(invitation: &Invitation) -> laravel::Result<String> {
    url::temporary_signed_route(invitation_logins::show, invitation.expires_at, invitation)
}
