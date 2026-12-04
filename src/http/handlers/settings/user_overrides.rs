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

    let overrides: BTreeMap<Permission, bool> = granted
        .into_iter()
        .map(|p| (p, true))
        .chain(denied.into_iter().map(|p| (p, false)))
        .collect();

    audit::transaction(async || access::set_overrides(&company, &member, &overrides).await).await?;

    inertia::flash("toast", format!("Overrides saved for {}.", member.name))?;

    Ok(Redirect::back())
}
