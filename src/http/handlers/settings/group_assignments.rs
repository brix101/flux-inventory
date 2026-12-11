use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::access::{self, Permission};
use crate::audit;
use crate::models::{Company, CompanyPolicy, Group, User};

/// Adds several users to a group, or removes them from it, from the users list.
#[laravel::input]
#[validate(authenticated)]
pub struct GroupAssignment {
    #[validate(min_items(1), max_items(200), distinct)]
    user_ids: Vec<i64>,
    #[validate(exists(Group::id, filter = Group::company_id.eq(route::<Company>("company"))))]
    group_id: i64,
    #[validate(required, one_of("add", "remove"))]
    action: String,
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<GroupAssignment>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersManage))
        .await?;

    let members = company
        .users()
        .query()
        .filter(User::id.is_in(&form.user_ids))
        .get()
        .await?;
    if members.len() != form.user_ids.len() {
        invalid!(user_ids => "Some of these people aren't members of this company.");
    }

    let group = audit::transaction(async || {
        // Under the lock, with the group's permissions and limit as they are now.
        let own = access::lock_access(&company, &user, Permission::UsersManage).await?;
        let group = Group::find_or_fail(form.group_id).await?;
        if form.action == "add" {
            let giving = access::permissions_given_by(company.id, &[group.id]).await?;
            if let Some(refusal) = own.beyond(giving) {
                invalid!(group_id => refusal);
            }
            if let Some(refusal) = own.groups_beyond_limit(company.id, &[group.id]).await? {
                invalid!(group_id => refusal);
            }
        }
        for member in &members {
            if form.action == "add" {
                access::add_to_group(&group, member).await?;
            } else {
                access::remove_from_group(&group, member).await?;
            }
        }
        access::ensure_an_administrator(company.id).await?;
        Ok(group)
    })
    .await?;

    let verb = if form.action == "add" {
        "added to"
    } else {
        "removed from"
    };
    inertia::flash(
        "toast",
        format!("{} people {verb} {}.", members.len(), group.full_name()),
    )?;

    Ok(Redirect::back())
}
