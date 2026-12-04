use laravel::auth::Authenticated;
use laravel::db;
use laravel::inertia;
use laravel::model::joined;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::access::{self, Permission};
use crate::models::{Company, CompanyPolicy, Group, GroupUser, User};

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
    let already = group.users().query().filter(User::id.eq(member.id)).exists().await?;
    if already {
        invalid!(user_id => "This person is already in the group.");
    }

    group
        .users()
        .attach((&member, joined!(GroupUser { company_id: company.id })))
        .await?;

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

    db::transaction(async |_| {
        group.users().detach(&member).await?;
        access::ensure_an_administrator(company.id).await
    })
    .await?;

    inertia::flash("toast", format!("{} removed from {}.", member.name, group.full_name()))?;

    Ok(Redirect::back())
}
