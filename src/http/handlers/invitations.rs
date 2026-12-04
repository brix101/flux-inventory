use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::access;
use crate::audit;
use crate::http::handlers::{dashboard, sessions};
use crate::models::{Company, Invitation, User};

#[laravel::input]
#[validate(anyone)]
pub struct AcceptInvitation {
    #[validate(max_length(255))]
    name: Option<String>,
    #[validate(password, confirmed)]
    password: Option<Password>,
}

pub async fn show(invitation: Invitation) -> laravel::Result<Page> {
    let company = Company::query().find_or_fail(invitation.company_id).await?;

    if !invitation.is_open() {
        return Ok(inertia::render(
            "auth/InvitationExpired",
            props! { "companyName" => company.name },
        ));
    }

    let has_account = User::query().filter(User::email.eq(&invitation.email)).exists().await?;

    Ok(inertia::render(
        "auth/AcceptInvitation",
        props! {
            "email" => invitation.email,
            "companyName" => company.name,
            "hasAccount" => has_account,
        },
    ))
}

pub async fn update(
    auth: Auth<User>,
    invitation: Invitation,
    Valid(form): Valid<AcceptInvitation>,
) -> laravel::Result<Redirect> {
    laravel::abort_unless(invitation.is_open(), 403)?;

    let company = Company::query().find_or_fail(invitation.company_id).await?;
    let existing = User::query().filter(User::email.eq(&invitation.email)).first().await?;

    let new_account = match (&existing, form.name.as_deref(), &form.password) {
        (Some(_), _, _) => None,
        (None, None | Some(""), _) => invalid!(name => "Enter your name."),
        (None, _, None) => invalid!(password => "Choose a password."),
        (None, Some(name), Some(password)) => Some((name, password)),
    };

    let (user, is_new) = audit::transaction(async || {
        let (user, is_new) = match (existing, new_account) {
            (Some(user), _) => (user, false),
            (None, Some((name, password))) => {
                let user = create!(User {
                    name: name,
                    email: &invitation.email,
                    password: password,
                })
                .await?;
                (user, true)
            }
            (None, None) => laravel::abort!(422),
        };
        // Accepting happens before login, so say who is acting.
        audit::act_as(&user);

        let is_member = company.users().query().filter(User::id.eq(user.id)).exists().await?;
        if !is_member {
            access::add_member(&company, &user, is_new).await?;
        }

        let mut invitation = invitation;
        update!(invitation {
            accepted_at: laravel::now()
        })
        .await?;

        Ok((user, is_new))
    })
    .await?;

    if !is_new {
        return Ok(redirect!(sessions::create).with(
            "status",
            format!("You now have access to {}. Log in to continue.", company.name),
        ));
    }

    auth.login(&user).await?;

    Ok(redirect!(dashboard::show, &company))
}
