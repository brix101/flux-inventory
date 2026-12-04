use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;
use laravel::{mail, url};

use crate::http::handlers::invitations;
use crate::mail::CompanyInvitation;
use crate::models::{Company, CompanyPolicy, Invitation, User};

#[laravel::input]
#[validate(authenticated)]
pub struct InviteMember {
    #[transform(lowercase)]
    #[validate(required, email, max_length(255))]
    email: String,
}

pub async fn index(user: Authenticated<User>, company: Company) -> laravel::Result<Page> {
    let members = company.users().query().order_by(User::name).get().await?;
    let invitations = Invitation::query()
        .filter(Invitation::company_id.eq(company.id) & Invitation::accepted_at.is_null())
        .filter(Invitation::expires_at.gt(laravel::now()))
        .order_by(Invitation::email)
        .get()
        .await?;
    let can_manage = user.can(CompanyPolicy::manage_members, &company).await?;

    Ok(inertia::render(
        "settings/Members",
        props! {
            "company" => company,
            "members" => members,
            "invitations" => invitations,
            "canManage" => can_manage,
        },
    ))
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<InviteMember>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::manage_members, &company).await?;

    if let Some(existing) = User::query().filter(User::email.eq(&form.email)).first().await? {
        let is_member = company
            .users()
            .query()
            .filter(User::id.eq(existing.id))
            .exists()
            .await?;
        if is_member {
            invalid!(email => "This person is already a member.");
        }

        company.users().attach(&existing).await?;
        inertia::flash(
            "toast",
            format!("{} now has access to {}.", existing.name, company.name),
        )?;

        return Ok(Redirect::back());
    }

    let invitation = create!(Invitation {
        company: &company,
        email: &form.email,
        invited_by_id: Some(user.id),
        expires_at: laravel::now().plus(7.days()),
    })
    .await?;

    let url = url::temporary_signed_route(invitations::show, 7.days(), &invitation)?;

    mail::to(form.email.as_str())
        .queue(CompanyInvitation {
            company_name: company.name.clone(),
            inviter_name: user.name.clone(),
            url,
        })
        .await?;

    inertia::flash("toast", format!("Invitation sent to {}.", form.email))?;

    Ok(Redirect::back())
}
