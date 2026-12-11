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
    let added = audit::transaction(async || {
        // Under the lock, with the group's permissions and limit as they are now.
        let own = access::lock_access(&company, &user, Permission::UsersManage).await?;
        // A group deleted meanwhile is gone (404), not a foreign key error.
        let group = Group::find_or_fail(group.id).await?;
        let giving = access::permissions_given_by(company.id, &[group.id]).await?;
        if let Some(refusal) = own.beyond(giving) {
            invalid!(user_id => refusal);
        }
        if let Some(refusal) = own.groups_beyond_limit(company.id, &[group.id]).await? {
            invalid!(user_id => refusal);
        }
        access::add_to_group(&group, &member).await
    })
    .await?;
    if !added {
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
        access::lock_access(&company, &user, Permission::UsersManage).await?;
        access::remove_from_group(&group, &member).await?;
        access::ensure_an_administrator(company.id).await
    })
    .await?;

    inertia::flash("toast", format!("{} removed from {}.", member.name, group.full_name()))?;

    Ok(Redirect::back())
}
