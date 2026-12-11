use std::collections::BTreeMap;

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::access::{self, Permission};
use crate::audit;
use crate::http::handlers::settings::parse_permissions;
use crate::models::{Company, CompanyPolicy, User};

/// The user form's Overrides tab: permissions granted or denied on top of the groups.
#[laravel::input]
#[validate(authenticated)]
pub struct UserOverrides {
    #[serde(default)]
    #[validate(max_items(100))]
    granted: Vec<String>,
    #[serde(default)]
    #[validate(max_items(100))]
    denied: Vec<String>,
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    member: User,
    Valid(form): Valid<UserOverrides>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersManage))
        .await?;

    let granted = match parse_permissions(&form.granted) {
        Ok(permissions) => permissions,
        Err(name) => invalid!(granted => format!("Unknown permission {name}.")),
    };
    let denied = match parse_permissions(&form.denied) {
        Ok(permissions) => permissions,
        Err(name) => invalid!(denied => format!("Unknown permission {name}.")),
    };
    if let Some(both) = granted.iter().find(|p| denied.contains(p)) {
        invalid!(denied => format!("{} can't be granted and denied at once.", both.name()));
    }

    if granted.contains(&Permission::PurchaseOrdersApprove) {
        invalid!(granted => access::APPROVING_COMES_FROM_A_GROUP);
    }

    let approve = Permission::PurchaseOrdersApprove;
    let still_denies_approve = denied.contains(&approve);
    let overrides: BTreeMap<Permission, bool> = granted
        .iter()
        .map(|p| (*p, true))
        .chain(denied.iter().map(|p| (*p, false)))
        .collect();

    audit::transaction(async || {
        // Under the lock, with the member's overrides and groups as they are now.
        let own = access::lock_access(&company, &user, Permission::UsersManage).await?;
        let current = access::fresh_grants(company.id, member.id).await?;
        // Grants someone else already gave may stay; new ones must be within the editor's own access.
        let new_grants = granted
            .iter()
            .copied()
            .filter(|p| current.overrides.get(p) != Some(&true));
        if let Some(refusal) = own.beyond(new_grants) {
            invalid!(granted => refusal);
        }
        // Lifting a denial of approving gives back the limit the member's groups give.
        if current.overrides.get(&approve) == Some(&false)
            && !still_denies_approve
            && let Some(giving) = &current.group_po_approval_limit
            && let Some(refusal) = own.beyond_limit(giving)
        {
            invalid!(denied => refusal);
        }
        access::set_overrides(&company, &member, &overrides).await?;
        if !access::has_an_administrator(company.id).await? {
            invalid!(denied => access::NEEDS_AN_ADMINISTRATOR);
        }
        Ok(())
    })
    .await?;

    inertia::flash("toast", format!("Overrides saved for {}.", member.name))?;

    Ok(Redirect::back())
}
