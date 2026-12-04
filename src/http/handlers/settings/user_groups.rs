use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;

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

    audit::transaction(async || {
        access::set_user_groups(&company, &member, &form.group_ids).await?;
        access::ensure_an_administrator(company.id).await
    })
    .await?;

    inertia::flash("toast", format!("Access rights saved for {}.", member.name))?;

    Ok(Redirect::back())
}
