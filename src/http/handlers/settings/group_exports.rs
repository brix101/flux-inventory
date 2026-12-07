use laravel::auth::Authenticated;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::task;

use crate::access::{App, Permission};
use crate::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use crate::http::handlers::settings::groups::{self, GroupFilters};
use crate::models::{Company, CompanyPolicy, User};

/// Admin → Groups as `.xlsx`: the page's groups with its search and app filter, in page order
/// (the Group by app order, without header rows), across every page.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<GroupFilters>,
    request: Request,
) -> laravel::Result<Download> {
    export::ensure_from_export_button(&request)?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RolesManage))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::DataExport))
        .await?;

    let sheet = sheet(&company, &filters).await?;
    let rows = sheet.rows.len();
    let timezone = export::timezone(&company);
    let bytes = task::spawn_blocking(move || export::workbook(&sheet, &timezone)).await??;
    export::log(&company, "Groups", &groups::describe(&filters), rows).await?;

    Ok(export::download("groups", &company, bytes))
}

/// The export's sheet: App, Name, and the member and permission counts the page shows. Refuses
/// more than [`MAX_ROWS`] groups.
pub async fn sheet(company: &Company, filters: &GroupFilters) -> laravel::Result<Sheet> {
    let groups = groups::query(company, filters).limit(MAX_ROWS as u64 + 1).get().await?;
    export::too_many(groups.len())?;

    let rows = groups
        .iter()
        .map(|group| {
            let app = group.app.as_deref().and_then(App::from_key).map(App::label);
            vec![
                Cell::text(app),
                Cell::Text(group.name.clone()),
                Cell::Count(count(group.users.count())),
                Cell::Count(count(group.permissions.count())),
            ]
        })
        .collect();

    Ok(Sheet {
        name: "Groups".to_owned(),
        columns: vec![
            Column::new("App", Kind::Text),
            Column::new("Name", Kind::Text),
            Column::new("Members", Kind::Count),
            Column::new("Permissions", Kind::Count),
        ],
        rows,
    })
}

fn count(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
