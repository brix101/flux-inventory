use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::access::{self, Permission};
use crate::audit;
use crate::models::{Company, CompanyPolicy, Group, User};

#[laravel::input]
#[validate(authenticated)]
pub struct AddMember {
    user_id: i64,
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    group: Group,
    Valid(form): Valid<AddMember>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersManage))
        .await?;

    let Some(member) = company
        .users()
        .query()
        .filter(User::id.eq(form.user_id))
        .first()
        .await?
    else {
        invalid!(user_id => "This person isn't a member of this company.");
    };
    let grantable = access::grantable(&user, company.id).await?;
    let giving = access::permissions_given_by(company.id, &[group.id]).await?;
    if let Some(refusal) = access::beyond_own_access(&grantable, giving) {
        invalid!(user_id => refusal);
    }
    if !audit::transaction(async || access::add_to_group(&group, &member).await).await? {
        invalid!(user_id => "This person is already in the group.");
    }

    inertia::flash("toast", format!("{} added to {}.", member.name, group.full_name()))?;

    Ok(Redirect::back())
}

pub async fn destroy(
    user: Authenticated<User>,
    company: Company,
    group: Group,
    member: User,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersManage))
        .await?;

    audit::transaction(async || {
        access::remove_from_group(&group, &member).await?;
        access::ensure_an_administrator(company.id).await
    })
    .await?;

    inertia::flash("toast", format!("{} removed from {}.", member.name, group.full_name()))?;

    Ok(Redirect::back())
}
