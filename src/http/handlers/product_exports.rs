use laravel::auth::Authenticated;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::task;

use crate::access::Permission;
use crate::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use crate::http::handlers::products::{self, ProductFilters, ProductList, Rows};
use crate::http::handlers::stock_levels;
use crate::models::{Company, CompanyPolicy, PriceSource, User};

/// The Products list as `.xlsx`: the page's search, filters, Group by order and sort, every page.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<ProductFilters>,
    request: Request,
) -> laravel::Result<Download> {
    export::ensure_from_export_button(&request)?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::DataExport))
        .await?;

    let list = products::query(&company, &filters).await?;
    let filters_text = products::describe(&filters, &list.paths);
    let sheet = list_sheet(&user, &company, &list).await?;
    let rows = sheet.rows.len();
    let timezone = export::timezone(&company);
    let bytes = task::spawn_blocking(move || export::workbook(&sheet, &timezone)).await??;
    export::log(&company, "Products", &filters_text, rows).await?;

    Ok(export::download("products", &company, bytes))
}

/// The export's sheet as `user` may see it, refused with more than [`MAX_ROWS`] rows.
pub async fn sheet(user: &User, company: &Company, filters: &ProductFilters) -> laravel::Result<Sheet> {
    list_sheet(user, company, &products::query(company, filters).await?).await
}

async fn list_sheet(user: &User, company: &Company, list: &ProductList) -> laravel::Result<Sheet> {
    let show_cost = stock_levels::shows_cost(user, company).await?;
    let found = list.ordered.clone().limit(MAX_ROWS as u64 + 1).get().await?;
    export::too_many(found.len())?;

    let rows = Rows::load(company, list, &found, show_cost).await?;

    let currency = &company.currency;
    let mut columns = vec![
        Column::new("Name", Kind::Text),
        Column::new("SKU", Kind::Text),
        Column::new("Barcode", Kind::Text),
        Column::new("Category", Kind::Text),
        Column::new("Type", Kind::Text),
        Column::new("Stock unit", Kind::Text),
        Column::new(format!("Sale price ({currency})"), Kind::Price),
        Column::new("Price from", Kind::Text),
        Column::new("Reorder level", Kind::Quantity),
    ];
    if show_cost {
        columns.push(Column::new(format!("Average cost ({currency})"), Kind::Price));
    }
    columns.push(Column::new("Status", Kind::Text));
    columns.push(Column::new("Owner", Kind::Text));

    let cells = found
        .into_iter()
        .map(|product| {
            let row = rows.row(product);

            let mut cells = vec![
                Cell::Text(row.name),
                Cell::Text(row.sku),
                Cell::text(row.barcode),
                Cell::text(row.category_path),
                Cell::Text(row.product_type.label().to_owned()),
                Cell::Text(row.stock_unit),
                row.sale_price.map_or(Cell::Empty, Cell::Price),
                Cell::text(row.price_source.map(price_from)),
                row.reorder_level.map_or(Cell::Empty, Cell::Quantity),
            ];
            if let Some(average_cost) = row.average_cost {
                cells.push(Cell::Price(average_cost));
            }
            cells.push(Cell::Text(row.status.label().to_owned()));
            cells.push(Cell::Text(row.owner));
            cells
        })
        .collect();

    Ok(Sheet {
        name: "Products".to_owned(),
        columns,
        rows: cells,
    })
}

fn price_from(source: PriceSource) -> &'static str {
    match source {
        PriceSource::Company => "This company",
        PriceSource::Shared => "Shared",
    }
}
