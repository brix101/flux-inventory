use laravel::auth::Authenticated;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::task;

use crate::access::Permission;
use crate::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use crate::models::{Company, CompanyPolicy, User};
use crate::purchase_order_list::{self, PurchaseOrderListQuery, Rows};

/// The Purchase orders list as `.xlsx`: the page's search, filters, Group by order and sort, every
/// page.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<PurchaseOrderListQuery>,
    request: Request,
) -> laravel::Result<Download> {
    export::ensure_from_export_button(&request)?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::DataExport))
        .await?;

    let waiting = purchase_order_list::waiting_for_me(&user, &company, &filters).await?;
    let sheet = sheet_of(&company, &filters, waiting).await?;
    let rows = sheet.rows.len();
    let timezone = export::timezone(&company);
    let bytes = task::spawn_blocking(move || export::workbook(&sheet, &timezone)).await??;
    let filters_text = purchase_order_list::describe(&company, &filters).await?;
    export::log(&company, "Purchase orders", &filters_text, rows).await?;

    Ok(export::download("purchase-orders", &company, bytes))
}

/// The export's sheet, refused with more than [`MAX_ROWS`] rows. Without a viewer, Waiting for me
/// matches nothing; the export itself uses [`sheet_of`] with the user's.
pub async fn sheet(company: &Company, filters: &PurchaseOrderListQuery) -> laravel::Result<Sheet> {
    sheet_of(company, filters, None).await
}

/// [`sheet`] with Waiting for me's condition (`purchase_order_list::waiting_for_me`).
pub async fn sheet_of(
    company: &Company,
    filters: &PurchaseOrderListQuery,
    waiting: Option<laravel::db::Condition>,
) -> laravel::Result<Sheet> {
    let list = purchase_order_list::query(company, filters, waiting);
    let found = list.ordered.clone().limit(MAX_ROWS as u64 + 1).get().await?;
    export::too_many(found.len())?;
    let rows = Rows::load(list.grouping, &found).await?;

    let columns = vec![
        Column::new("Number", Kind::Text),
        Column::new("Supplier", Kind::Text),
        Column::new(
            format!("Created ({})", export::timezone(company).iana_name().unwrap_or("UTC")),
            Kind::DateTime,
        ),
        Column::new("Expected date", Kind::Text),
        Column::new("State", Kind::Text),
        Column::new(format!("Total ({})", company.currency), Kind::Amount),
        Column::new("Created by", Kind::Text),
    ];
    let cells = found
        .into_iter()
        .map(|order| {
            let row = rows.row(order);
            vec![
                Cell::Text(row.number),
                Cell::Text(row.supplier),
                Cell::DateTime(row.created_at),
                Cell::text(row.expected_date.map(|date| date.to_string())),
                Cell::Text(row.state.label().to_owned()),
                Cell::Amount(row.total),
                Cell::Text(row.created_by.unwrap_or_else(|| "Removed user".to_owned())),
            ]
        })
        .collect();

    Ok(Sheet {
        name: "Purchase orders".to_owned(),
        columns,
        rows: cells,
    })
}
