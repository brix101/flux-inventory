//! Purchase → Receipts' Export (`purchase-orders:view` and `data:export`): the list's filtered
//! rows.

use laravel::auth::Authenticated;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::task;

use crate::access::Permission;
use crate::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use crate::models::{Company, CompanyPolicy, User};
use crate::receipt_list::{self, ReceiptListQuery, Rows};

/// The Receipts list as `.xlsx`: the page's search, filters, Group by order and sort, every page.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<ReceiptListQuery>,
    request: Request,
) -> laravel::Result<Download> {
    export::ensure_from_export_button(&request)?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::DataExport))
        .await?;

    let sheet = sheet(&company, &filters).await?;
    let rows = sheet.rows.len();
    let timezone = export::timezone(&company);
    let bytes = task::spawn_blocking(move || export::workbook(&sheet, &timezone)).await??;
    let filters_text = receipt_list::describe(&company, &filters).await?;
    export::log(&company, "Receipts", &filters_text, rows).await?;

    Ok(export::download("receipts", &company, bytes))
}

/// The export's sheet, refused with more than [`MAX_ROWS`] rows.
pub async fn sheet(company: &Company, filters: &ReceiptListQuery) -> laravel::Result<Sheet> {
    let list = receipt_list::query(company, filters);
    let found = list.ordered.clone().limit(MAX_ROWS as u64 + 1).get().await?;
    export::too_many(found.len())?;
    let rows = Rows::load(company, list.grouping, &found).await?;

    let columns = vec![
        Column::new("Number", Kind::Text),
        Column::new("Purchase order", Kind::Text),
        Column::new("Supplier", Kind::Text),
        Column::new(
            format!(
                "Received at ({})",
                export::timezone(company).iana_name().unwrap_or("UTC")
            ),
            Kind::DateTime,
        ),
        Column::new("Location", Kind::Text),
        Column::new("Received by", Kind::Text),
    ];
    let cells = found
        .into_iter()
        .map(|receipt| {
            let row = rows.row(receipt);
            vec![
                Cell::Text(row.number),
                Cell::Text(row.purchase_order.number),
                Cell::Text(row.supplier),
                Cell::DateTime(row.received_at),
                Cell::Text(row.location),
                Cell::Text(row.received_by.unwrap_or_else(|| "Removed user".to_owned())),
            ]
        })
        .collect();

    Ok(Sheet {
        name: "Receipts".to_owned(),
        columns,
        rows: cells,
    })
}
