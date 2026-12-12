use laravel::auth::Authenticated;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::task;

use crate::access::Permission;
use crate::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use crate::http::handlers::stock_levels::shows_cost;
use crate::http::handlers::stock_moves::{self, MoveFilters, Rows};
use crate::models::{Company, CompanyPolicy, User};

/// The Moves list as `.xlsx` (`stock-movements:view` and `data:export`): the page's search and
/// filters, newest first, every page.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<MoveFilters>,
    request: Request,
) -> laravel::Result<Download> {
    export::ensure_from_export_button(&request)?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::StockMovementsView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::DataExport))
        .await?;

    let sheet = sheet(&user, &company, &filters).await?;
    let filters_text = stock_moves::describe(&company, &filters).await?;
    let rows = sheet.rows.len();
    let timezone = export::timezone(&company);
    let bytes = task::spawn_blocking(move || export::workbook(&sheet, &timezone)).await??;
    export::log(&company, "Moves", &filters_text, rows).await?;

    Ok(export::download("moves", &company, bytes))
}

/// The export's sheet as `user` may see it, refused with more than [`MAX_ROWS`] rows.
pub async fn sheet(user: &User, company: &Company, filters: &MoveFilters) -> laravel::Result<Sheet> {
    let show_cost = shows_cost(user, company).await?;
    let found = stock_moves::query(company, filters)
        .limit(MAX_ROWS as u64 + 1)
        .get()
        .await?;
    export::too_many(found.len())?;
    // The file holds the receipt numbers, never links.
    let rows = Rows::load(company, &found, show_cost, false).await?;

    let mut columns = vec![
        Column::new(
            format!("Date ({})", export::timezone(company).iana_name().unwrap_or("UTC")),
            Kind::DateTime,
        ),
        Column::new("Product", Kind::Text),
        Column::new("SKU", Kind::Text),
        Column::new("From", Kind::Text),
        Column::new("To", Kind::Text),
        Column::new("Quantity", Kind::Quantity),
        Column::new("Unit", Kind::Text),
        Column::new("Kind", Kind::Text),
        Column::new("Reason", Kind::Text),
        Column::new("Note", Kind::Text),
        Column::new("By", Kind::Text),
        Column::new("Document", Kind::Text),
    ];
    if show_cost {
        columns.push(Column::new(format!("Unit cost ({})", company.currency), Kind::Price));
    }

    let cells = found
        .into_iter()
        .map(|stock_move| {
            let row = rows.row(stock_move);
            let mut cells = vec![
                Cell::DateTime(row.created_at),
                Cell::Text(row.product),
                Cell::Text(row.sku),
                Cell::text(row.from),
                Cell::text(row.to),
                Cell::Quantity(row.quantity),
                Cell::Text(row.unit),
                Cell::Text(row.kind.label().to_owned()),
                Cell::text(row.reason.map(|reason| reason.label())),
                Cell::text(row.note),
                Cell::Text(row.user_name.unwrap_or_else(|| "System".to_owned())),
                Cell::text(row.document),
            ];
            if let Some(cost) = row.unit_cost {
                cells.push(Cell::Price(cost));
            }
            cells
        })
        .collect();

    Ok(Sheet {
        name: "Moves".to_owned(),
        columns,
        rows: cells,
    })
}
