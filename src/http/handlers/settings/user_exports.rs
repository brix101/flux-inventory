use laravel::auth::Authenticated;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::task;

use crate::access::Permission;
use crate::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use crate::http::handlers::settings::company_groups;
use crate::http::handlers::settings::users::{self, UserFilters, groups_of};
use crate::models::{Company, CompanyPolicy, User};

/// Admin → Users as `.xlsx`: the page's members with its search, group and sort, across every page.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<UserFilters>,
    request: Request,
) -> laravel::Result<Download> {
    export::ensure_from_export_button(&request)?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::DataExport))
        .await?;

    let sheet = sheet(&company, &filters).await?;
    let rows = sheet.rows.len();
    let timezone = export::timezone(&company);
    let bytes = task::spawn_blocking(move || export::workbook(&sheet, &timezone)).await??;
    export::log(&company, "Users", &users::describe(&company, &filters).await?, rows).await?;

    Ok(export::download("users", &company, bytes))
}

/// The export's sheet: Name, Email and the member's groups in this company. Refuses more than
/// [`MAX_ROWS`] members.
pub async fn sheet(company: &Company, filters: &UserFilters) -> laravel::Result<Sheet> {
    let members = users::query(company, filters).limit(MAX_ROWS as u64 + 1).get().await?;
    export::too_many(members.len())?;
    let groups = company_groups(company.id).await?;

    let rows = members
        .iter()
        .map(|member| {
            let names: Vec<String> = groups_of(member, &groups).map(|g| g.full_name()).collect();
            vec![
                Cell::Text(member.name.clone()),
                Cell::Text(member.email.clone()),
                Cell::Text(names.join(", ")),
            ]
        })
        .collect();

    Ok(Sheet {
        name: "Users".to_owned(),
        columns: vec![
            Column::new("Name", Kind::Text),
            Column::new("Email", Kind::Text),
            Column::new("Groups", Kind::Text),
        ],
        rows,
    })
}
