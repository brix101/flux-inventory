use crate::support;

use crate::support::{TwoCompanies, cell_format, join, product, put_in_groups, read_sheet, two_companies, zip_entry};
use app::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use app::http::handlers::product_exports;
use app::http::handlers::products::ProductFilters;
use app::models::{AuditLog, Company, CompanyProduct, GroupPermission, Product, ProductType, User};
use calamine::Data;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use serde_json::{Value, json};

/// Both members manage inventory (which includes `data:export` and `products:edit`).
async fn managers() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager"]).await?;
    Ok(s)
}

fn filters(query: Value) -> ProductFilters {
    serde_json::from_value(query).expect("product filters")
}

/// The Products export's file as `user` gets it in `company`, read back row by row.
async fn products_file(user: &User, company: &Company, query: Value) -> laravel::Result<(Vec<u8>, Vec<Vec<Data>>)> {
    let sheet = product_exports::sheet(user, company, &filters(query)).await?;
    let bytes = export::workbook(&sheet, &export::timezone(company))?;
    let rows = read_sheet(&bytes);
    Ok((bytes, rows))
}

fn headers(rows: &[Vec<Data>]) -> Vec<String> {
    rows[0].iter().map(ToString::to_string).collect()
}

/// The cell under `header` in the data row whose first column (Name) is `name`.
fn cell<'a>(rows: &'a [Vec<Data>], name: &str, header: &str) -> &'a Data {
    let col = headers(rows)
        .iter()
        .position(|h| h == header)
        .unwrap_or_else(|| panic!("no column {header}"));
    let row = rows
        .iter()
        .find(|row| row[0] == Data::String(name.to_owned()))
        .unwrap_or_else(|| panic!("no row {name}"));
    row.get(col).unwrap_or(&Data::Empty)
}

/// The Excel reference of the cell under `header` in data row `n` (1 = first data row).
fn reference(rows: &[Vec<Data>], header: &str, n: usize) -> String {
    let col = headers(rows).iter().position(|h| h == header).expect("the column");
    let letter = char::from(b'A' + u8::try_from(col).expect("a narrow sheet"));
    format!("{letter}{}", n + 1)
}

fn number(data: &Data) -> f64 {
    match data {
        Data::Float(value) => *value,
        Data::Int(value) => *value as f64,
        other => panic!("expected a number, got {other:?}"),
    }
}

/// The number as Rust prints its shortest round-trip text, as a decimal.
fn exact(data: &Data) -> Decimal {
    number(data).to_string().parse().expect("a decimal")
}

fn dec(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

fn sheet(columns: Vec<Column>, rows: Vec<Vec<Cell>>) -> Sheet {
    Sheet {
        name: "Test".to_owned(),
        columns,
        rows,
    }
}

#[laravel::test]
async fn the_products_file_has_the_pages_rows_in_the_pages_order(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    for n in 0..60 {
        product(&s.alpha, &format!("Widget {n:02}"), &format!("W-{n:02}")).await?;
    }
    product(&s.alpha, "Gadget", "G-1").await?;

    let mut on_pages = Vec::new();
    for page in 1.. {
        let url = format!("/alpha/products?search=widget&sort=-name&per_page=25&page={page}");
        let response = app.get(url).acting_as(&s.alpha_user).await;
        let products = response
            .assert_ok()
            .assert_inertia()
            .prop("products")
            .cloned()
            .expect("products");
        let rows = products["data"].as_array().cloned().unwrap_or_default();
        if rows.is_empty() {
            break;
        }
        on_pages.extend(
            rows.iter()
                .map(|row| row["name"].as_str().unwrap_or_default().to_owned()),
        );
    }
    assert_eq!(on_pages.len(), 60, "three pages of widgets");

    let (_, rows) = products_file(&s.alpha_user, &s.alpha, json!({ "search": "widget", "sort": "-name" })).await?;
    let in_file: Vec<String> = rows[1..].iter().map(|row| row[0].to_string()).collect();
    assert_eq!(in_file, on_pages);
    assert_eq!(in_file.first().map(String::as_str), Some("Widget 59"));

    Ok(())
}

#[laravel::test]
async fn the_products_file_keeps_group_by_order_without_header_rows(_app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    create!(Product::factory() {
        name: "Assembly",
        sku: "SV-1",
        owner_company: &s.alpha,
        product_type: ProductType::Service,
    })
    .await?;
    product(&s.alpha, "Bolt", "B-1").await?;

    let (_, rows) = products_file(&s.alpha_user, &s.alpha, json!({ "group_by": "type" })).await?;
    let names: Vec<String> = rows[1..].iter().map(|row| row[0].to_string()).collect();
    assert_eq!(
        names,
        ["Bolt", "Assembly"],
        "Stocked first, then Service, no group rows"
    );

    Ok(())
}

#[laravel::test]
async fn prices_costs_and_levels_read_back_exactly_with_their_formats(_app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;
    create!(CompanyProduct::factory().for_product(&bolt) {
        company_id: s.alpha.id,
        sale_price: Some(dec("0.1235")),
        average_cost: dec("3.3333"),
        reorder_level: Some(dec("12.5")),
    })
    .await?;

    let (bytes, rows) = products_file(&s.alpha_user, &s.alpha, json!({})).await?;
    let currency = &s.alpha.currency;
    let price = format!("Sale price ({currency})");
    let cost = format!("Average cost ({currency})");

    assert_eq!(exact(cell(&rows, "Bolt", &price)), dec("0.1235"));
    assert_eq!(exact(cell(&rows, "Bolt", &cost)), dec("3.3333"));
    assert_eq!(exact(cell(&rows, "Bolt", "Reorder level")).normalized(), dec("12.5"));
    assert_eq!(cell_format(&bytes, &reference(&rows, &price, 1)), "#,##0.0000");
    assert_eq!(cell_format(&bytes, &reference(&rows, &cost, 1)), "#,##0.0000");
    assert_eq!(cell_format(&bytes, &reference(&rows, "Reorder level", 1)), "#,##0.000");
    assert_eq!(
        cell(&rows, "Bolt", "Price from"),
        &Data::String("This company".to_owned())
    );

    Ok(())
}

#[laravel::test]
async fn the_products_file_has_every_agreed_column(_app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    product(&s.beta, "Bolt", "B-1").await?;

    let (_, rows) = products_file(&s.alpha_user, &s.alpha, json!({})).await?;
    let currency = &s.alpha.currency;
    assert_eq!(
        headers(&rows),
        [
            "Name".to_owned(),
            "SKU".to_owned(),
            "Barcode".to_owned(),
            "Category".to_owned(),
            "Type".to_owned(),
            "Stock unit".to_owned(),
            format!("Sale price ({currency})"),
            "Price from".to_owned(),
            "Reorder level".to_owned(),
            format!("Average cost ({currency})"),
            "Status".to_owned(),
            "Owner".to_owned(),
        ]
    );
    assert_eq!(cell(&rows, "Bolt", "Type"), &Data::String("Stocked".to_owned()));
    assert_eq!(cell(&rows, "Bolt", "Stock unit"), &Data::String("pcs".to_owned()));
    assert_eq!(cell(&rows, "Bolt", "Status"), &Data::String("Active".to_owned()));
    assert_eq!(cell(&rows, "Bolt", "Owner"), &Data::String("Beta".to_owned()));

    Ok(())
}

#[laravel::test]
async fn codes_and_formula_like_names_stay_text(_app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    product(&s.alpha, "=1+1", "00123").await?;

    let (bytes, rows) = products_file(&s.alpha_user, &s.alpha, json!({})).await?;
    let xml = zip_entry(&bytes, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("<c r=\"A2\""), "the sheet has the product's row");
    assert!(!xml.contains("<f>") && !xml.contains("<f "), "no formulas anywhere");
    assert_eq!(rows[1][0], Data::String("=1+1".to_owned()));
    assert_eq!(rows[1][1], Data::String("00123".to_owned()));

    Ok(())
}

#[laravel::test]
async fn without_settings_here_the_cost_is_zero_and_the_level_empty_as_on_the_product_page(
    app: Application,
) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;

    app.get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .equals("settings.averageCost", "0.0000")
        .equals("settings.reorderLevel", Value::Null);

    let (_, rows) = products_file(&s.alpha_user, &s.alpha, json!({})).await?;
    let currency = &s.alpha.currency;
    assert_eq!(
        exact(cell(&rows, "Bolt", &format!("Average cost ({currency})"))),
        Decimal::default()
    );
    assert_eq!(cell(&rows, "Bolt", "Reorder level"), &Data::Empty);

    Ok(())
}

#[laravel::test]
async fn the_average_cost_is_left_out_without_products_edit(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_manager"]).await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;
    create!(CompanyProduct::factory().for_product(&bolt) {
        company_id: s.alpha.id,
        average_cost: dec("3.3333"),
    })
    .await?;

    let (_, rows) = products_file(&s.alpha_user, &s.alpha, json!({})).await?;
    assert!(!headers(&rows).iter().any(|h| h.starts_with("Average cost")));
    assert!(
        !rows[1]
            .iter()
            .any(|cell| matches!(cell, Data::Float(v) if (*v - 3.3333).abs() < 1e-9))
    );

    Ok(())
}

#[laravel::test]
async fn alphas_products_file_never_shows_betas_prices_or_hidden_status(_app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let bolt = product(&s.beta, "Bolt", "B-1").await?;
    create!(CompanyProduct::factory().for_product(&bolt) {
        company_id: s.beta.id,
        active: false,
        sale_price: Some(dec("77.77")),
        average_cost: dec("5.5"),
        reorder_level: Some(dec("9")),
    })
    .await?;

    let (_, rows) = products_file(&s.alpha_user, &s.alpha, json!({})).await?;
    let currency = &s.alpha.currency;
    assert_eq!(cell(&rows, "Bolt", "Status"), &Data::String("Active".to_owned()));
    assert_eq!(cell(&rows, "Bolt", &format!("Sale price ({currency})")), &Data::Empty);
    assert_eq!(cell(&rows, "Bolt", "Reorder level"), &Data::Empty);
    assert_eq!(
        exact(cell(&rows, "Bolt", &format!("Average cost ({currency})"))),
        Decimal::default()
    );

    // Beta's own file does show them hidden there.
    let (_, rows) = products_file(&s.beta_user, &s.beta, json!({ "status": "hidden" })).await?;
    assert_eq!(cell(&rows, "Bolt", "Status"), &Data::String("Hidden".to_owned()));
    assert_eq!(
        exact(cell(&rows, "Bolt", &format!("Sale price ({currency})"))),
        dec("77.77")
    );

    Ok(())
}

#[laravel::test]
async fn exporting_products_downloads_the_file_and_writes_one_entry(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    product(&s.alpha, "Bolt", "B-1").await?;
    product(&s.alpha, "Nut", "N-1").await?;

    let today = laravel::now()
        .timestamp()
        .to_zoned_datetime(export::timezone(&s.alpha))
        .strftime("%Y-%m-%d")
        .to_string();
    let response = app
        .get("/alpha/products/export?search=bolt&sort=-sku")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await;
    response
        .assert_ok()
        .assert_download(&format!("products-alpha-{today}.xlsx"))
        .assert_header("cache-control", "no-store")
        .assert_header_contains("content-type", "spreadsheetml");
    let length: usize = response
        .header("content-length")
        .expect("a length")
        .parse()
        .expect("a number");
    assert!(length > 1000, "a real workbook, got {length} bytes");

    let entries = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .get()
        .await?;
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.company_id, Some(s.alpha.id));
    assert_eq!(entry.user_id, Some(s.alpha_user.id));
    assert_eq!((entry.record_type.as_str(), entry.record_id), ("company", s.alpha.id));
    let changes: Vec<(String, Option<String>)> = entry
        .changes
        .0
        .iter()
        .map(|change| (change.field.clone(), change.new.clone()))
        .collect();
    assert_eq!(
        changes,
        [
            ("List".to_owned(), Some("Products".to_owned())),
            (
                "Filters".to_owned(),
                Some("Search \"bolt\"; sorted by SKU (Z–A)".to_owned())
            ),
            ("Rows".to_owned(), Some("1".to_owned())),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn an_export_needs_data_export_and_the_lists_view_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Products:view without data:export.
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    app.get("/alpha/products/export")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    // Data:export (Administrator) without products:view.
    put_in_groups(&s.beta, &s.beta_user, &["settings_admin"]).await?;
    app.get("/beta/products/export")
        .acting_as(&s.beta_user)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    // Both: allowed.
    put_in_groups(&s.beta, &s.beta_user, &["inventory_user"]).await?;
    app.get("/beta/products/export")
        .acting_as(&s.beta_user)
        .header("accept", "application/json")
        .await
        .assert_ok();

    let refused = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported") & AuditLog::company_id.eq(s.alpha.id))
        .count()
        .await?;
    assert_eq!(refused, 0, "a refused export writes nothing");

    Ok(())
}

#[laravel::test]
async fn another_companys_export_is_out_of_reach(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    app.get("/beta/products/export")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    // A member of both gets only the company in the URL.
    join(&s.beta, &s.alpha_user).await?;
    app.get("/beta/products/export")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn data_export_goes_to_every_manager_and_the_administrator(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    for (key, allowed) in [
        ("inventory_manager", true),
        ("purchase_manager", true),
        ("sales_manager", true),
        ("settings_admin", true),
        ("inventory_user", false),
        ("purchase_user", false),
        ("sales_all", false),
        ("viewer", false),
    ] {
        let group = support::group(&s.alpha, key).await?;
        let names: Vec<String> = GroupPermission::query()
            .filter(GroupPermission::group_id.eq(group.id))
            .pluck(GroupPermission::permission)
            .await?;
        assert_eq!(names.iter().any(|name| name == "data:export"), allowed, "{key}");
    }
    Ok(())
}

#[laravel::test]
async fn a_signed_out_export_request_gets_401(app: Application) -> laravel::Result<()> {
    let s = managers().await?;

    let login_page = app.get("/login").await;
    let export = app
        .get("/alpha/products/export")
        .with_cookies_from(&login_page)
        .header("accept", "application/json")
        .await;
    export.assert_unauthorized();

    // It never becomes the page shown after login.
    app.post("/login")
        .with_cookies_from(&login_page)
        .with_cookies_from(&export)
        .form([("email", s.alpha_user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("/");

    Ok(())
}

#[laravel::test]
async fn too_many_rows_are_refused(_app: Application) -> laravel::Result<()> {
    assert!(export::too_many(MAX_ROWS).is_ok());
    assert!(export::too_many(MAX_ROWS + 1).is_err());
    Ok(())
}

#[test]
fn amount_cells_keep_large_and_small_amounts_exact_with_two_decimals() {
    let file = sheet(
        vec![Column::new("Total (PHP)", Kind::Amount)],
        vec![
            vec![Cell::Amount(dec("999999999999.99"))],
            vec![Cell::Amount(dec("0.10"))],
        ],
    );
    let bytes = export::workbook(&file, &TimeZone::UTC).expect("a workbook");
    let rows = read_sheet(&bytes);

    assert_eq!(exact(&rows[1][0]), dec("999999999999.99"));
    assert_eq!(exact(&rows[2][0]).normalized(), dec("0.10").normalized());
    assert_eq!(cell_format(&bytes, "A2"), "#,##0.00");
    assert_eq!(cell_format(&bytes, "A3"), "#,##0.00");
}

#[test]
fn every_cell_kind_gets_its_format_and_the_header_is_text() {
    let file = sheet(
        vec![
            Column::new("Price", Kind::Price),
            Column::new("Quantity", Kind::Quantity),
            Column::new("Count", Kind::Count),
            Column::new("Note", Kind::Text),
            Column::new("Empty", Kind::Text),
        ],
        vec![vec![
            Cell::Price(dec("0.1235")),
            Cell::Quantity(dec("12.5")),
            Cell::Count(1234),
            Cell::Text("@SUM(A1)".to_owned()),
            Cell::Empty,
        ]],
    );
    let bytes = export::workbook(&file, &TimeZone::UTC).expect("a workbook");
    let rows = read_sheet(&bytes);

    assert_eq!(rows[0][0], Data::String("Price".to_owned()));
    assert_eq!(cell_format(&bytes, "A2"), "#,##0.0000");
    assert_eq!(cell_format(&bytes, "B2"), "#,##0.000");
    assert_eq!(cell_format(&bytes, "C2"), "#,##0");
    assert_eq!(number(&rows[1][2]), 1234.0);
    assert_eq!(rows[1][3], Data::String("@SUM(A1)".to_owned()));
    assert_eq!(rows[1].get(4).unwrap_or(&Data::Empty), &Data::Empty);
}

#[test]
fn dates_are_excel_dates_in_the_companys_timezone() {
    let manila = TimeZone::get("Asia/Manila").expect("a timezone");
    let moment: Timestamp = "2027-03-31T16:30:00Z".parse().expect("a moment");
    let file = sheet(
        vec![Column::new("Changed at (Asia/Manila)", Kind::DateTime)],
        vec![vec![Cell::DateTime(moment)]],
    );
    let bytes = export::workbook(&file, &manila).expect("a workbook");
    let rows = read_sheet(&bytes);

    let Data::DateTime(date) = &rows[1][0] else {
        panic!("expected a date, got {:?}", rows[1][0]);
    };
    let (year, month, day, hour, minute, _, _) = date.to_ymd_hms_milli();
    assert_eq!((year, month, day, hour, minute), (2027, 4, 1, 0, 30));
    assert_eq!(cell_format(&bytes, "A2"), "yyyy-mm-dd hh:mm");
}

#[test]
fn text_longer_than_an_excel_cell_is_cut_with_an_ellipsis_instead_of_failing_the_file() {
    // Excel counts UTF-16 units: each emoji is two, so 20,000 of them are 40,000 units.
    let fits = "a".repeat(32_767);
    let file = sheet(
        vec![Column::new("Notes", Kind::Text)],
        vec![
            vec![Cell::Text("😀".repeat(20_000))],
            vec![Cell::Text("b".repeat(40_000))],
            vec![Cell::Text(fits.clone())],
        ],
    );
    let bytes = export::workbook(&file, &TimeZone::UTC).expect("a workbook despite the long text");
    let rows = read_sheet(&bytes);

    let Data::String(emoji) = &rows[1][0] else {
        panic!("text")
    };
    assert_eq!(emoji.encode_utf16().count(), 32_767);
    assert!(emoji.ends_with("😀…"), "cut between characters, never inside one");
    let Data::String(plain) = &rows[2][0] else {
        panic!("text")
    };
    assert_eq!(plain.chars().count(), 32_767);
    assert!(plain.ends_with("b…"));
    assert_eq!(rows[3][0], Data::String(fits), "text that fits is kept whole");
}
