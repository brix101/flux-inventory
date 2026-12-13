//! The Requisitions list as Excel (`requisitions:view` and `data:export`).

use laravel::auth::Authenticated;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::task;

use crate::access::{self, Permission};
use crate::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use crate::models::{Company, CompanyPolicy, User};
use crate::requisition_list::{self, RequisitionListQuery, Rows};

/// The Requisitions list as `.xlsx`: the page's search, filters, Group by order and sort, every
/// page. The POs column only with `purchase-orders:view`; no supplier anywhere (the list has none).
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<RequisitionListQuery>,
    request: Request,
) -> laravel::Result<Download> {
    export::ensure_from_export_button(&request)?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::DataExport))
        .await?;
    let sees_orders = access::allows(&user, &company, Permission::PurchaseOrdersView).await?;

    let waiting = requisition_list::waiting_for_me(&user, &company, &filters).await?;
    let sheet = sheet(&company, &filters, waiting, sees_orders).await?;
    let rows = sheet.rows.len();
    let timezone = export::timezone(&company);
    let bytes = task::spawn_blocking(move || export::workbook(&sheet, &timezone)).await??;
    let filters_text = requisition_list::describe(&filters).await?;
    export::log(&company, "Requisitions", &filters_text, rows).await?;

    Ok(export::download("requisitions", &company, bytes))
}

/// The export's sheet, refused with more than [`MAX_ROWS`] rows. `waiting` is Waiting for me's
/// condition for the viewer (`requisition_list::waiting_for_me`); `None` when the filter is off.
/// `sees_orders`: the viewer holds `purchase-orders:view`, which adds the POs column.
pub async fn sheet(
    company: &Company,
    filters: &RequisitionListQuery,
    waiting: Option<laravel::db::Condition>,
    sees_orders: bool,
) -> laravel::Result<Sheet> {
    let list = requisition_list::query(company, filters, waiting);
    let found = list.ordered.clone().limit(MAX_ROWS as u64 + 1).get().await?;
    export::too_many(found.len())?;
    let rows = Rows::load(company, list.grouping, &found, sees_orders).await?;

    let mut columns = vec![
        Column::new("Number", Kind::Text),
        Column::new("State", Kind::Text),
        Column::new("Needed by", Kind::Text),
        Column::new("Purpose", Kind::Text),
        Column::new("Lines", Kind::Count),
    ];
    if sees_orders {
        columns.push(Column::new("Purchase orders", Kind::Text));
    }
    columns.extend([
        Column::new("Created by", Kind::Text),
        Column::new(
            format!("Created ({})", export::timezone(company).iana_name().unwrap_or("UTC")),
            Kind::DateTime,
        ),
    ]);
    let cells = found
        .into_iter()
        .map(|requisition| {
            let row = rows.row(requisition);
            let mut cells = vec![
                Cell::Text(row.number),
                Cell::Text(row.state.label().to_owned()),
                Cell::text(row.needed_by.map(|date| date.to_string())),
                Cell::text(row.reason),
                Cell::Count(row.lines),
            ];
            if let Some(orders) = row.purchase_orders {
                let numbers: Vec<String> = orders.into_iter().map(|order| order.number).collect();
                cells.push(Cell::Text(numbers.join(", ")));
            }
            cells.extend([
                Cell::Text(row.created_by.unwrap_or_else(|| "Removed user".to_owned())),
                Cell::DateTime(row.created_at),
            ]);
            cells
        })
        .collect();

    Ok(Sheet {
        name: "Requisitions".to_owned(),
        columns,
        rows: cells,
    })
}
