use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;
use laravel::{mail, url};
use serde::Serialize;

use crate::access::{self, Permission};
use crate::audit;
use crate::http::handlers::invitations;
use crate::http::handlers::settings::{GroupSummary, apps, company_groups, permission_catalogue};
use crate::mail::CompanyInvitation;
use crate::models::{Company, CompanyPolicy, Invitation, User};

#[laravel::input]
#[validate(authenticated)]
pub struct InviteMember {
    #[transform(lowercase)]
    #[validate(required, email, max_length(255))]
    email: String,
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

pub async fn index(user: Authenticated<User>, company: Company) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersView))
        .await?;

    let groups = company_groups(company.id).await?;
    let members = company.users().query().order_by(User::name).get().await?;
    let rows: Vec<UserRow> = members
        .into_iter()
        .map(|member| UserRow {
            groups: groups
                .iter()
                .filter(|g| g.users.iter().any(|u| u.id == member.id))
                .map(GroupSummary::from)
                .collect(),
            id: member.id,
            name: member.name,
            email: member.email,
        })
        .collect();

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
            "users" => rows,
            "groups" => groups.iter().map(GroupSummary::from).collect::<Vec<_>>(),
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
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersManage))
        .await?;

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

        audit::transaction(async || access::add_member(&company, &existing, false).await).await?;
        inertia::flash(
            "toast",
            format!("{} now has access to {}.", existing.name, company.name),
        )?;

        return Ok(Redirect::back());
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
    let effective: Vec<EffectivePermission> = Permission::ALL
        .iter()
        .map(|p| EffectivePermission {
            name: p.name(),
            allowed: grants.allows(*p),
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
            "history" => inertia::defer(async move || audit::history(company_id, "user", member_id).await),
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
