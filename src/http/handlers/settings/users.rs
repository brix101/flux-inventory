use laravel::auth::Authenticated;
use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::mail;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;

use crate::access::{self, Permission};
use crate::audit;
use crate::http::handlers::invitations;
use crate::http::handlers::settings::{GroupSummary, apps, company_groups, permission_catalogue};
use crate::list::page_size;
use crate::mail::CompanyInvitation;
use crate::models::{Company, CompanyPolicy, Group, Invitation, User};

#[laravel::input]
#[validate(authenticated)]
pub struct InviteMember {
    #[transform(lowercase)]
    #[validate(required, email, max_length(255))]
    email: String,
}

#[laravel::query]
#[derive(Serialize)]
pub struct UserFilters {
    #[validate(max_length(100))]
    search: Option<String>,
    group: Option<i64>,
    #[validate(one_of("name", "-name"))]
    sort: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    per_page: Option<u64>,
}

#[derive(Serialize)]
struct UserRow {
    id: i64,
    name: String,
    email: String,
    groups: Vec<GroupSummary>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EffectivePermission {
    name: &'static str,
    allowed: bool,
    groups: Vec<String>,
    #[serde(rename = "override")]
    override_: Option<bool>,
}

pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<UserFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersView))
        .await?;

    let groups = company_groups(company.id).await?;
    let members = query(&company, &filters)
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1)
        .appends(&filters)
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/settings/users", company.code))
        .map(|member| UserRow {
            groups: groups_of(&member, &groups).map(GroupSummary::from).collect(),
            id: member.id,
            name: member.name,
            email: member.email,
        });

    let invitations = Invitation::query()
        .filter(Invitation::company_id.eq(company.id) & Invitation::accepted_at.is_null())
        .filter(Invitation::expires_at.gt(laravel::now()))
        .order_by(Invitation::email)
        .get()
        .await?;
    let can_manage = user
        .can(CompanyPolicy::allows, (&company, &Permission::UsersManage))
        .await?;

    Ok(inertia::render(
        "settings/users/Index",
        props! {
            "company" => company,
            "users" => members,
            "filters" => filters,
            "groups" => groups.iter().map(GroupSummary::from).collect::<Vec<_>>(),
            "invitations" => invitations,
            "canManage" => can_manage,
        },
    ))
}

/// The company's members matching the list's search, group and sort, in page order: the Users
/// page and its export share it.
pub(crate) fn query(company: &Company, filters: &UserFilters) -> db::Builder<User> {
    let name_order = match filters.sort.as_deref() {
        Some("-name") => User::name.desc(),
        _ => User::name.asc(),
    };
    let company_id = company.id;
    company
        .users()
        .query()
        .when_some(filters.search.as_deref(), |q, term| {
            q.filter(User::name.contains(term) | User::email.contains(term))
        })
        .when_some(filters.group, |q, id| {
            q.has_where(User::groups, Group::id.eq(id) & Group::company_id.eq(company_id))
        })
        .order_by(name_order)
        .order_by(User::id)
}

/// The groups `member` is in, from the company's groups (loaded with their users).
pub(crate) fn groups_of<'a>(member: &User, groups: &'a [Group]) -> impl Iterator<Item = &'a Group> {
    let member_id = member.id;
    groups.iter().filter(move |g| g.users.iter().any(|u| u.id == member_id))
}

/// The list's filters in words, for the export's history entry: `Search "ana"; Group Sales:
/// Manager; sorted by Name (Z–A)`, or `No filters`.
pub(crate) async fn describe(company: &Company, filters: &UserFilters) -> laravel::Result<String> {
    let mut parts = Vec::new();
    if let Some(term) = &filters.search {
        parts.push(format!("Search \"{term}\""));
    }
    if let Some(id) = filters.group {
        let group = Group::query()
            .filter(Group::id.eq(id) & Group::company_id.eq(company.id))
            .first()
            .await?;
        parts.push(match group {
            Some(group) => format!("Group {}", group.full_name()),
            None => format!("Group #{id}"),
        });
    }
    match filters.sort.as_deref() {
        Some("-name") => parts.push("sorted by Name (Z–A)".to_owned()),
        Some(_) => parts.push("sorted by Name (A–Z)".to_owned()),
        None => {}
    }
    Ok(if parts.is_empty() {
        "No filters".to_owned()
    } else {
        parts.join("; ")
    })
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<InviteMember>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersManage))
        .await?;

    // Existing accounts get an invitation too: they accept it themselves, and the answer
    // doesn't tell whether the email has an account.
    let is_member = company
        .users()
        .query()
        .filter(User::email.eq(&form.email))
        .exists()
        .await?;
    if is_member {
        invalid!(email => "This person is already a member.");
    }

    let invitation = audit::transaction(async || {
        create!(Invitation {
            company: &company,
            email: &form.email,
            invited_by_id: Some(user.id),
            expires_at: laravel::now().plus(7.days()),
        })
        .await
    })
    .await?;

    let url = invitations::link(&invitation)?;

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

pub async fn edit(user: Authenticated<User>, company: Company, member: User) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersView))
        .await?;

    let groups = company_groups(company.id).await?;
    let member_group_ids: Vec<i64> = groups
        .iter()
        .filter(|g| g.users.iter().any(|u| u.id == member.id))
        .map(|g| g.id)
        .collect();

    let grants = access::grants(company.id, member.id).await?;
    let held = grants.effective();
    let effective: Vec<EffectivePermission> = Permission::ALL
        .iter()
        .map(|p| EffectivePermission {
            name: p.name(),
            allowed: held.contains(p),
            groups: grants.from_groups.get(p).cloned().unwrap_or_default(),
            override_: grants.overrides.get(p).copied(),
        })
        .collect();
    let can_manage = user
        .can(CompanyPolicy::allows, (&company, &Permission::UsersManage))
        .await?;

    let (company_id, member_id) = (company.id, member.id);

    Ok(inertia::render(
        "settings/users/Edit",
        props! {
            "history" => inertia::defer(async move || audit::history(company_id, "user", member_id).await).rescue(),
            "company" => company,
            "member" => member,
            "groups" => groups.iter().map(GroupSummary::from).collect::<Vec<_>>(),
            "memberGroupIds" => member_group_ids,
            "apps" => apps(),
            "permissions" => permission_catalogue(),
            "effective" => effective,
            "canManage" => can_manage,
        },
    ))
}
