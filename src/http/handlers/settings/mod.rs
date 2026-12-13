pub mod audit_exports;
pub mod audit_logs;
pub mod company;
pub mod group_assignments;
pub mod group_exports;
pub mod group_members;
pub mod groups;
pub mod taxes;
pub mod user_exports;
pub mod user_groups;
pub mod user_overrides;
pub mod users;

use serde::Serialize;

use crate::access::{App, Permission};
use crate::models::Group;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSummary {
    id: i64,
    name: String,
    full_name: String,
    app: Option<String>,
    level: i32,
    is_default: bool,
}

impl From<&Group> for GroupSummary {
    fn from(group: &Group) -> Self {
        GroupSummary {
            id: group.id,
            name: group.name.clone(),
            full_name: group.full_name(),
            app: group.app.clone(),
            level: group.level,
            is_default: group.is_default(),
        }
    }
}

/// The company's groups in the order the pages show them: by app, then level.
pub async fn company_groups(company_id: i64) -> laravel::Result<Vec<Group>> {
    let mut groups = Group::query()
        .filter(Group::company_id.eq(company_id))
        .with(Group::users)
        .get()
        .await?;
    groups.sort_by_key(|g| {
        let app = g.app.as_deref().and_then(App::from_key);
        (app.is_none(), app, g.level, g.name.clone())
    });
    Ok(groups)
}

#[derive(Serialize)]
pub struct AppOption {
    key: &'static str,
    label: &'static str,
}

pub fn apps() -> Vec<AppOption> {
    App::ALL
        .iter()
        .filter(|app| **app != App::General)
        .map(|app| AppOption {
            key: app.key(),
            label: app.label(),
        })
        .collect()
}

#[derive(Serialize)]
pub struct PermissionOption {
    name: &'static str,
    label: &'static str,
    app: &'static str,
}

pub fn permission_catalogue() -> Vec<PermissionOption> {
    Permission::ALL
        .iter()
        .map(|p| PermissionOption {
            name: p.name(),
            label: p.label(),
            app: p.app().key(),
        })
        .collect()
}

/// Turns submitted permission names into permissions, or names the first unknown one.
pub fn parse_permissions(names: &[String]) -> Result<Vec<Permission>, String> {
    names
        .iter()
        .map(|name| Permission::from_name(name).ok_or_else(|| name.clone()))
        .collect()
}
