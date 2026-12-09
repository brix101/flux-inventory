//! The Contacts list as `.xlsx`, with this company's terms and notes.

use laravel::auth::Authenticated;
use laravel::db;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::task;

use crate::access::Permission;
use crate::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use crate::http::handlers::partners::{self, PartnerFilters, Rows};
use crate::models::{Company, CompanyPolicy, Partner, User, ViewableRoles};

/// The Contacts list as `.xlsx`: the page's search, filters and sort, every page, plus the address
/// and this company's terms and notes.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<PartnerFilters>,
    request: Request,
) -> laravel::Result<Download> {
    export::ensure_from_export_button(&request)?;
    let viewable = ViewableRoles::load(&user, &company).await?;
    viewable.ensure_any()?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::DataExport))
        .await?;

    let sheet = list_sheet(&company, partners::query(&company, &filters, viewable)).await?;
    let rows = sheet.rows.len();
    let timezone = export::timezone(&company);
    let bytes = task::spawn_blocking(move || export::workbook(&sheet, &timezone)).await??;
    export::log(&company, "Contacts", &partners::describe(&filters), rows).await?;

    Ok(export::download("contacts", &company, bytes))
}

/// The export's sheet as `user` may see it, refused with more than [`MAX_ROWS`] rows.
pub async fn sheet(user: &User, company: &Company, filters: &PartnerFilters) -> laravel::Result<Sheet> {
    let viewable = ViewableRoles::load(user, company).await?;
    viewable.ensure_any()?;
    list_sheet(company, partners::query(company, filters, viewable)).await
}

async fn list_sheet(company: &Company, ordered: db::Builder<Partner>) -> laravel::Result<Sheet> {
    let found = ordered.limit(MAX_ROWS as u64 + 1).get().await?;
    export::too_many(found.len())?;
    let rows = Rows::load(company, &found).await?;

    let columns = vec![
        Column::new("Name", Kind::Text),
        Column::new("Customer", Kind::Text),
        Column::new("Supplier", Kind::Text),
        Column::new("Email", Kind::Text),
        Column::new("Phone", Kind::Text),
        Column::new("Address", Kind::Text),
        Column::new("Description", Kind::Text),
        Column::new("Owner", Kind::Text),
        Column::new("Customer terms (days)", Kind::Count),
        Column::new("Supplier terms (days)", Kind::Count),
        Column::new("Notes", Kind::Text),
        Column::new("Status", Kind::Text),
    ];

    let cells = found
        .into_iter()
        .map(|partner| {
            // Only this company's row: another company's terms and notes never reach the file.
            let here = rows.settings(partner.id);
            let days = |days: Option<i32>| days.map_or(Cell::Empty, |days| Cell::Count(days.into()));
            vec![
                Cell::Text(partner.name.clone()),
                Cell::Text(yes_no(partner.is_customer)),
                Cell::Text(yes_no(partner.is_supplier)),
                Cell::text(partner.email.clone()),
                Cell::text(partner.phone.clone()),
                Cell::text(partner.address.clone()),
                Cell::text(partner.description.clone()),
                Cell::Text(rows.owner(&partner)),
                // A role the contact lost keeps its stored terms, but they don't show.
                days(
                    here.and_then(|row| row.customer_payment_days)
                        .filter(|_| partner.is_customer),
                ),
                days(
                    here.and_then(|row| row.supplier_payment_days)
                        .filter(|_| partner.is_supplier),
                ),
                Cell::text(here.and_then(|row| row.notes.clone())),
                Cell::Text(rows.status(&partner).label().to_owned()),
            ]
        })
        .collect();

    Ok(Sheet {
        name: "Contacts".to_owned(),
        columns,
        rows: cells,
    })
}

fn yes_no(flag: bool) -> String {
    if flag { "Yes" } else { "No" }.to_owned()
}
