use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::access::{self, Permission};
use crate::audit;
use crate::models::{Company, CompanyPolicy, Group, User};

/// The user form's Access Rights tab: the complete set of groups the user should be in.
#[laravel::input]
#[validate(authenticated)]
pub struct UserGroups {
    #[serde(default)]
    #[validate(
        bail,
        max_items(100),
        each(exists(Group::id, filter = Group::company_id.eq(route::<Company>("company")))),
    )]
    group_ids: Vec<i64>,
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    member: User,
    Valid(form): Valid<UserGroups>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersManage))
        .await?;

    let current = Group::query()
        .filter(Group::company_id.eq(company.id))
        .has_where(Group::users, User::id.eq(member.id))
        .pluck(Group::id)
        .await?;
    let added: Vec<i64> = form
        .group_ids
        .iter()
        .copied()
        .filter(|id| !current.contains(id))
        .collect();
    let grantable = access::grantable(&user, company.id).await?;
    let giving = access::permissions_given_by(company.id, &added).await?;
    if let Some(refusal) = access::beyond_own_access(&grantable, giving) {
        invalid!(group_ids => refusal);
    }

    audit::transaction(async || {
        access::set_user_groups(&company, &member, &form.group_ids).await?;
        access::ensure_an_administrator(company.id).await
    })
    .await?;

    inertia::flash("toast", format!("Access rights saved for {}.", member.name))?;

    Ok(Redirect::back())
}
