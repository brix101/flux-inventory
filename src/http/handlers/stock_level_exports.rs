use laravel::auth::Authenticated;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::task;

use crate::access::Permission;
use crate::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use crate::http::handlers::stock_levels::{self, Rows, StockFilters, StockList};
use crate::models::{Company, CompanyPolicy, User};

/// The Stock list as `.xlsx` (`stock-levels:view` and `data:export`): the page's search, filters
/// and Group by order, every page.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<StockFilters>,
    request: Request,
) -> laravel::Result<Download> {
    export::ensure_from_export_button(&request)?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::StockLevelsView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::DataExport))
        .await?;

    let sheet = sheet(&user, &company, &filters).await?;
    let filters_text = stock_levels::describe(&company, &filters).await?;
    let rows = sheet.rows.len();
    let timezone = export::timezone(&company);
    let bytes = task::spawn_blocking(move || export::workbook(&sheet, &timezone)).await??;
    export::log(&company, "Stock", &filters_text, rows).await?;

    Ok(export::download("stock", &company, bytes))
}

/// The export's sheet as `user` may see it, refused with more than [`MAX_ROWS`] rows.
pub async fn sheet(user: &User, company: &Company, filters: &StockFilters) -> laravel::Result<Sheet> {
    list_sheet(user, company, &stock_levels::query(company, filters).await?).await
}

async fn list_sheet(user: &User, company: &Company, list: &StockList) -> laravel::Result<Sheet> {
    let show_value = stock_levels::shows_cost(user, company).await?;
    let found = list.ordered.clone().limit(MAX_ROWS as u64 + 1).get().await?;
    export::too_many(found.len())?;
    let rows = Rows::load(company, list.grouping, &found, show_value).await?;

    let mut columns = vec![
        Column::new("Product", Kind::Text),
        Column::new("SKU", Kind::Text),
        Column::new("Location", Kind::Text),
        Column::new("On hand", Kind::Quantity),
        Column::new("Reserved", Kind::Quantity),
        Column::new("Available", Kind::Quantity),
        Column::new("Unit", Kind::Text),
    ];
    if show_value {
        columns.push(Column::new(format!("Value ({})", company.currency), Kind::Amount));
    }

    let cells = found
        .into_iter()
        .map(|level| {
            let row = rows.row(level);
            let mut cells = vec![
                Cell::Text(row.product),
                Cell::Text(row.sku),
                Cell::Text(row.location),
                Cell::Quantity(row.on_hand),
                Cell::Quantity(row.reserved),
                Cell::Quantity(row.available),
                Cell::Text(row.unit),
            ];
            if let Some(value) = row.value {
                cells.push(Cell::Amount(value));
            }
            cells
        })
        .collect();

    Ok(Sheet {
        name: "Stock".to_owned(),
        columns,
        rows: cells,
    })
}
