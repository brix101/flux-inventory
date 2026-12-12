//! The Stock and Moves lists and their exports.

use crate::support::{
    assert_cannot_reach, join, location, main_location, main_warehouse, product, put_in_groups, read_sheet, receive,
    two_companies,
};
use app::access;
use app::export::{self, Sheet};
use app::http::handlers::stock_level_exports;
use app::http::handlers::stock_levels::StockFilters;
use app::http::handlers::stock_move_exports;
use app::http::handlers::stock_moves::MoveFilters;
use app::models::{AdjustmentReason, Category, Company, Product, User, Warehouse};
use app::stock::{self, NewMove};
use calamine::Data;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// A member of `company` in these default groups, with a fixed name.
async fn member(company: &Company, name: &str, email: &str, groups: &[&str]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, groups).await?;
    Ok(user)
}

/// A page's prop as `user` sees it.
async fn page_prop(app: &Application, user: &User, url: &str, prop: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    response
        .assert_ok()
        .assert_inertia()
        .prop(prop)
        .cloned()
        .unwrap_or_else(|| panic!("no prop {prop}"))
}

/// The rows of a list page.
async fn rows(app: &Application, user: &User, url: &str, prop: &str) -> Vec<Value> {
    page_prop(app, user, url, prop).await["data"]
        .as_array()
        .cloned()
        .expect("rows")
}

/// "Product @ Location" for each Stock row, in page order.
async fn levels(app: &Application, user: &User, url: &str) -> Vec<String> {
    rows(app, user, url, "levels")
        .await
        .iter()
        .map(|row| {
            format!(
                "{} @ {}",
                row["product"].as_str().unwrap(),
                row["location"].as_str().unwrap()
            )
        })
        .collect()
}

async fn transfer(company: &Company, product: &Product, from: i64, to: i64, quantity: &str) -> laravel::Result<()> {
    stock::apply(company, vec![NewMove::transfer(product.id, from, to, d(quantity))]).await?;
    Ok(())
}

async fn adjust_out(company: &Company, product: &Product, from: i64, quantity: &str) -> laravel::Result<()> {
    stock::apply(
        company,
        vec![NewMove::adjust_out(
            product.id,
            from,
            d(quantity),
            AdjustmentReason::Damaged,
        )],
    )
    .await?;
    Ok(())
}

fn stock_filters(query: Value) -> StockFilters {
    serde_json::from_value(query).expect("stock filters")
}

fn move_filters(query: Value) -> MoveFilters {
    serde_json::from_value(query).expect("move filters")
}

/// A sheet written to `.xlsx` and read back, row by row (headers first).
fn file_rows(sheet: &Sheet, company: &Company) -> Vec<Vec<Data>> {
    let bytes = export::workbook(sheet, &export::timezone(company)).expect("a workbook");
    read_sheet(&bytes)
}

fn headers(rows: &[Vec<Data>]) -> Vec<String> {
    rows[0].iter().map(ToString::to_string).collect()
}

#[laravel::test]
async fn the_lists_and_their_exports_need_their_view_permissions(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // An administrator may export, but sees no stock.
    let admin = member(&s.alpha, "Ada Admin", "ada@test.test", &[access::ADMINISTRATOR]).await?;
    let viewer = member(&s.alpha, "Vic Viewer", "vic@test.test", &["viewer"]).await?;
    let manager = member(&s.alpha, "Max Manager", "max@test.test", &["inventory_manager"]).await?;

    for url in ["/alpha/stock", "/alpha/stock/moves"] {
        app.get(url).acting_as(&admin).await.assert_status(403);
        app.get(url).acting_as(&viewer).await.assert_ok();
    }
    for url in ["/alpha/stock/export", "/alpha/stock/moves/export"] {
        app.get(url)
            .acting_as(&admin)
            .header("accept", "application/json")
            .await
            .assert_status(403);
        // The viewer sees the lists but may not export them.
        app.get(url)
            .acting_as(&viewer)
            .header("accept", "application/json")
            .await
            .assert_status(403);
        app.get(url)
            .acting_as(&manager)
            .header("accept", "application/json")
            .await
            .assert_ok()
            .assert_download(&format!(
                "{}-alpha-{}.xlsx",
                if url.contains("moves") { "moves" } else { "stock" },
                laravel::now()
                    .timestamp()
                    .to_zoned_datetime(export::timezone(&s.alpha))
                    .strftime("%Y-%m-%d")
            ));
    }

    Ok(())
}

#[laravel::test]
async fn alpha_never_shows_betas_stock_or_moves(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let alpha_stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    receive(&s.alpha, &bolt, &alpha_stock, "3", "1.00").await?;
    receive(&s.beta, &bolt, &beta_stock, "7", "2.00").await?;

    assert_eq!(
        levels(&app, &s.alpha_user, "/alpha/stock").await,
        ["Hex bolt @ WH/Stock"]
    );
    let alpha_rows = rows(&app, &s.alpha_user, "/alpha/stock", "levels").await;
    assert_eq!(alpha_rows[0]["onHand"], "3.000");
    // Beta's location id in Alpha's filters finds nothing.
    let url = format!("/alpha/stock?location={}", beta_stock.id);
    assert!(levels(&app, &s.alpha_user, &url).await.is_empty());
    let url = format!("/alpha/stock/moves?location={}", beta_stock.id);
    assert!(rows(&app, &s.alpha_user, &url, "moves").await.is_empty());

    let moves = rows(&app, &s.alpha_user, "/alpha/stock/moves", "moves").await;
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0]["quantity"], "3.000");
    // Only Alpha's locations are offered.
    let offered = page_prop(&app, &s.alpha_user, "/alpha/stock", "locations").await;
    assert_eq!(offered.as_array().map(Vec::len), Some(1));

    let sheet = stock_level_exports::sheet(&s.alpha_user, &s.alpha, &stock_filters(json!({}))).await?;
    assert_eq!(sheet.rows.len(), 1);
    let sheet = stock_move_exports::sheet(&s.alpha_user, &s.alpha, &move_filters(json!({}))).await?;
    assert_eq!(sheet.rows.len(), 1);

    for url in [
        "/beta/stock",
        "/beta/stock/moves",
        "/beta/stock/export",
        "/beta/stock/moves/export",
    ] {
        assert_cannot_reach(&app, &s.alpha_user, url).await;
    }

    Ok(())
}

#[laravel::test]
async fn value_and_unit_cost_are_only_for_people_who_see_costs(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let clerk = member(&s.alpha, "Cleo Clerk", "cleo@test.test", &["inventory_user"]).await?;
    let manager = member(&s.alpha, "Max Manager", "max@test.test", &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let stock = main_location(&s.alpha).await?;
    // 1 × 2.0050 = 2.005: half up to 2.01 (half to even would give 2.00).
    receive(&s.alpha, &bolt, &stock, "1", "2.0050").await?;

    let row = &rows(&app, &manager, "/alpha/stock", "levels").await[0];
    assert_eq!(row["value"], "2.01");
    let row = &rows(&app, &manager, "/alpha/stock/moves", "moves").await[0];
    assert_eq!(row["unitCost"], "2.0050");

    let row = &rows(&app, &clerk, "/alpha/stock", "levels").await[0];
    assert!(row.get("value").is_none(), "no value: {row}");
    let row = &rows(&app, &clerk, "/alpha/stock/moves", "moves").await[0];
    assert!(row.get("unitCost").is_none(), "no unit cost: {row}");
    let can = page_prop(&app, &clerk, "/alpha/stock", "can").await;
    assert_eq!(
        can,
        json!({ "receive": false, "adjust": false, "transfer": true, "setCost": false })
    );

    // The exports leave out the same columns.
    let file = file_rows(
        &stock_level_exports::sheet(&clerk, &s.alpha, &stock_filters(json!({}))).await?,
        &s.alpha,
    );
    assert!(!headers(&file).iter().any(|header| header.starts_with("Value")));
    let file = file_rows(
        &stock_move_exports::sheet(&clerk, &s.alpha, &move_filters(json!({}))).await?,
        &s.alpha,
    );
    assert!(!headers(&file).iter().any(|header| header.contains("cost")));

    let file = file_rows(
        &stock_level_exports::sheet(&manager, &s.alpha, &stock_filters(json!({}))).await?,
        &s.alpha,
    );
    assert_eq!(headers(&file).last().map(String::as_str), Some("Value (PHP)"));
    assert_eq!(file[1].last(), Some(&Data::Float(2.01)));
    let file = file_rows(
        &stock_move_exports::sheet(&manager, &s.alpha, &move_filters(json!({}))).await?,
        &s.alpha,
    );
    assert_eq!(headers(&file).last().map(String::as_str), Some("Unit cost (PHP)"));
    assert_eq!(file[1].last(), Some(&Data::Float(2.005)));

    Ok(())
}

#[laravel::test]
async fn the_stock_list_searches_and_filters(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    let user = &s.alpha_user;
    let hardware = create!(Category::factory() { name: "Hardware" }).await?;
    let fasteners = create!(Category::factory() { name: "Fasteners", parent_id: Some(hardware.id) }).await?;
    let bolt = create!(Product::factory() {
        name: "Hex bolt", sku: "HB-1", owner_company: &s.alpha, category_id: Some(fasteners.id),
    })
    .await?;
    let nut = product(&s.alpha, "Hex nut", "HN-1").await?;
    let washer = product(&s.alpha, "Washer", "WS-1").await?;
    let main = main_warehouse(&s.alpha).await?;
    let stock = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main, "Shelf A").await?;
    let north = create!(Warehouse {
        company_id: s.alpha.id,
        name: "North",
        code: "NW"
    })
    .await?;
    let north_stock = location(&s.alpha, &north, "Stock").await?;
    receive(&s.alpha, &bolt, &stock, "10", "1.00").await?;
    transfer(&s.alpha, &bolt, stock.id, shelf.id, "4").await?;
    receive(&s.alpha, &nut, &north_stock, "5", "1.00").await?;
    receive(&s.alpha, &washer, &shelf, "2", "1.00").await?;
    // Emptied: its row stays, with nothing on hand.
    adjust_out(&s.alpha, &washer, shelf.id, "2").await?;

    // By product name, then location name.
    assert_eq!(
        levels(&app, user, "/alpha/stock").await,
        ["Hex bolt @ WH/Shelf A", "Hex bolt @ WH/Stock", "Hex nut @ NW/Stock"]
    );
    assert_eq!(
        levels(&app, user, "/alpha/stock?empty=1").await,
        [
            "Hex bolt @ WH/Shelf A",
            "Hex bolt @ WH/Stock",
            "Hex nut @ NW/Stock",
            "Washer @ WH/Shelf A"
        ]
    );
    assert_eq!(
        levels(&app, user, "/alpha/stock?search=nut").await,
        ["Hex nut @ NW/Stock"]
    );
    assert_eq!(
        levels(&app, user, "/alpha/stock?search=hb-").await,
        ["Hex bolt @ WH/Shelf A", "Hex bolt @ WH/Stock"]
    );
    assert_eq!(
        levels(&app, user, &format!("/alpha/stock?product={}", nut.id)).await,
        ["Hex nut @ NW/Stock"]
    );
    assert_eq!(
        levels(&app, user, &format!("/alpha/stock?warehouse={}", north.id)).await,
        ["Hex nut @ NW/Stock"]
    );
    assert_eq!(
        levels(&app, user, &format!("/alpha/stock?location={}&empty=1", shelf.id)).await,
        ["Hex bolt @ WH/Shelf A", "Washer @ WH/Shelf A"]
    );
    // A category includes its subcategories.
    assert_eq!(
        levels(&app, user, &format!("/alpha/stock?category={}", hardware.id)).await,
        ["Hex bolt @ WH/Shelf A", "Hex bolt @ WH/Stock"]
    );

    // Available is on hand − reserved, all in the stock unit with 3 decimals.
    let row = &rows(&app, user, "/alpha/stock?search=nut", "levels").await[0];
    assert_eq!(
        (
            row["onHand"].as_str(),
            row["reserved"].as_str(),
            row["available"].as_str(),
            row["unit"].as_str()
        ),
        (Some("5.000"), Some("0.000"), Some("5.000"), Some("pcs"))
    );
    assert_eq!(row["productId"], nut.id);
    assert_eq!(row["locationId"], north_stock.id);

    // The product filter's chip names the product.
    let chip = page_prop(&app, user, &format!("/alpha/stock?product={}", nut.id), "productFilter").await;
    assert_eq!(chip, json!({ "value": nut.id.to_string(), "label": "Hex nut" }));

    // Odd values fall back instead of failing the page.
    app.get("/alpha/stock?empty=yes&group_by=colour&per_page=7&product=abc")
        .acting_as(user)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn the_stock_list_groups_by_location_or_product(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    let user = &s.alpha_user;
    let stock = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    for n in 0..30 {
        let item = product(&s.alpha, &format!("Item {n:02}"), &format!("IT-{n:02}")).await?;
        receive(&s.alpha, &item, &stock, "2", "1.00").await?;
        transfer(&s.alpha, &item, stock.id, shelf.id, "1").await?;
    }

    // Grouped by location: Shelf A's 30 rows, then Stock's, 25 a page.
    let url = "/alpha/stock?group_by=location&per_page=25";
    let groups = page_prop(&app, user, url, "groups").await;
    assert_eq!(
        groups,
        json!([{ "key": shelf.id.to_string(), "label": "WH/Shelf A", "count": 30 }])
    );
    let page_rows = rows(&app, user, url, "levels").await;
    assert_eq!(page_rows[0]["groupKey"], shelf.id.to_string());
    let url = "/alpha/stock?group_by=location&per_page=25&page=2";
    let groups = page_prop(&app, user, url, "groups").await;
    assert_eq!(
        groups,
        json!([
            { "key": shelf.id.to_string(), "label": "WH/Shelf A", "count": 30 },
            { "key": stock.id.to_string(), "label": "WH/Stock", "count": 30 },
        ])
    );

    // Grouped by product: each product's two locations together.
    let url = "/alpha/stock?group_by=product&per_page=25";
    let page_rows = levels(&app, user, url).await;
    assert_eq!(
        page_rows[..3],
        ["Item 00 @ WH/Shelf A", "Item 00 @ WH/Stock", "Item 01 @ WH/Shelf A"]
    );
    let groups = page_prop(&app, user, url, "groups").await;
    assert_eq!(groups.as_array().map(Vec::len), Some(13), "Item 00 to Item 12");
    assert_eq!(groups[0]["label"], "Item 00");
    assert_eq!(groups[0]["count"], 2);
    // Not grouped: no headers and no group keys.
    let url = "/alpha/stock?per_page=25";
    assert_eq!(page_prop(&app, user, url, "groups").await, json!([]));
    assert!(rows(&app, user, url, "levels").await[0].get("groupKey").is_none());

    Ok(())
}

#[laravel::test]
async fn the_stock_export_holds_the_filtered_rows_across_pages(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let user = &s.alpha_user;
    let stock = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    for n in 0..30 {
        let widget = product(&s.alpha, &format!("Widget {n:02}"), &format!("W-{n:02}")).await?;
        receive(&s.alpha, &widget, &stock, "3", "1.00").await?;
        transfer(&s.alpha, &widget, stock.id, shelf.id, "1").await?;
    }
    let gadget = product(&s.alpha, "Gadget", "G-1").await?;
    receive(&s.alpha, &gadget, &stock, "1", "1.00").await?;

    let mut on_pages = Vec::new();
    for page in 1..=3 {
        let url = format!("/alpha/stock?search=widget&group_by=location&per_page=25&page={page}");
        on_pages.extend(levels(&app, user, &url).await);
    }
    assert_eq!(on_pages.len(), 60);

    let sheet = stock_level_exports::sheet(
        user,
        &s.alpha,
        &stock_filters(json!({ "search": "widget", "group_by": "location" })),
    )
    .await?;
    let file = file_rows(&sheet, &s.alpha);
    assert_eq!(
        headers(&file),
        [
            "Product",
            "SKU",
            "Location",
            "On hand",
            "Reserved",
            "Available",
            "Unit",
            "Value (PHP)"
        ]
    );
    let in_file: Vec<String> = file[1..].iter().map(|row| format!("{} @ {}", row[0], row[2])).collect();
    assert_eq!(in_file, on_pages);
    assert_eq!(file[1][3], Data::Float(1.0));

    Ok(())
}

#[laravel::test]
async fn the_moves_list_filters_and_its_export_holds_every_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let user = &s.alpha_user;
    let stock = main_location(&s.alpha).await?;
    let shelf = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf A").await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let nut = product(&s.alpha, "Hex nut", "HN-1").await?;
    receive(&s.alpha, &bolt, &stock, "10", "1.00").await?;
    transfer(&s.alpha, &bolt, stock.id, shelf.id, "4").await?;
    adjust_out(&s.alpha, &bolt, shelf.id, "1").await?;
    receive(&s.alpha, &nut, &shelf, "5", "1.00").await?;

    let kinds = |rows: Vec<Value>| -> Vec<String> {
        rows.iter()
            .map(|row| format!("{} {}", row["kind"].as_str().unwrap(), row["product"].as_str().unwrap()))
            .collect()
    };
    // Newest first.
    assert_eq!(
        kinds(rows(&app, user, "/alpha/stock/moves", "moves").await),
        [
            "receipt Hex nut",
            "adjustment Hex bolt",
            "transfer Hex bolt",
            "receipt Hex bolt"
        ]
    );
    let url = format!("/alpha/stock/moves?product={}", nut.id);
    assert_eq!(kinds(rows(&app, user, &url, "moves").await), ["receipt Hex nut"]);
    // A location matches either end.
    let url = format!("/alpha/stock/moves?location={}", shelf.id);
    assert_eq!(
        kinds(rows(&app, user, &url, "moves").await),
        ["receipt Hex nut", "adjustment Hex bolt", "transfer Hex bolt"]
    );
    assert_eq!(
        kinds(rows(&app, user, "/alpha/stock/moves?kind=transfer", "moves").await),
        ["transfer Hex bolt"]
    );
    assert_eq!(
        kinds(rows(&app, user, "/alpha/stock/moves?reason=damaged", "moves").await),
        ["adjustment Hex bolt"]
    );
    assert_eq!(
        kinds(rows(&app, user, "/alpha/stock/moves?search=hn-1", "moves").await),
        ["receipt Hex nut"]
    );
    // Dates are days in the company's timezone: today has them all, tomorrow none.
    let today = laravel::now()
        .timestamp()
        .to_zoned_datetime(export::timezone(&s.alpha))
        .strftime("%Y-%m-%d")
        .to_string();
    let url = format!("/alpha/stock/moves?from={today}&to={today}");
    assert_eq!(rows(&app, user, &url, "moves").await.len(), 4);
    let url = "/alpha/stock/moves?from=2999-01-01";
    assert!(rows(&app, user, url, "moves").await.is_empty());
    let url = "/alpha/stock/moves?to=2000-01-01";
    assert!(rows(&app, user, url, "moves").await.is_empty());

    // A row as the page shows it.
    let row = &rows(&app, user, "/alpha/stock/moves?kind=transfer", "moves").await[0];
    assert_eq!(row["from"], "WH/Stock");
    assert_eq!(row["to"], "WH/Shelf A");
    assert_eq!(row["quantity"], "4.000");
    assert_eq!(row["unit"], "pcs");
    assert_eq!(row["reason"], Value::Null);
    assert_eq!(row["document"], Value::Null);
    assert_eq!(row["unitCost"], "1.0000");
    let row = &rows(&app, user, "/alpha/stock/moves?kind=adjustment", "moves").await[0];
    assert_eq!(row["reason"], "damaged");
    assert_eq!(row["to"], Value::Null);

    // Across pages: 60 receipts, 25 a page, and the file holds the same rows in the same order.
    for n in 0..60 {
        let widget = product(&s.alpha, &format!("Widget {n:02}"), &format!("W-{n:02}")).await?;
        receive(&s.alpha, &widget, &stock, "1", "1.00").await?;
    }
    let mut on_pages = Vec::new();
    for page in 1..=3 {
        let url = format!("/alpha/stock/moves?search=widget&kind=receipt&per_page=25&page={page}");
        on_pages.extend(
            rows(&app, user, &url, "moves")
                .await
                .iter()
                .map(|row| row["sku"].as_str().unwrap().to_owned()),
        );
    }
    assert_eq!(on_pages.len(), 60);
    let sheet = stock_move_exports::sheet(
        user,
        &s.alpha,
        &move_filters(json!({ "search": "widget", "kind": "receipt" })),
    )
    .await?;
    let file = file_rows(&sheet, &s.alpha);
    assert_eq!(headers(&file)[0], format!("Date ({})", s.alpha.timezone));
    let in_file: Vec<String> = file[1..].iter().map(|row| row[2].to_string()).collect();
    assert_eq!(in_file, on_pages);
    assert_eq!(in_file.first().map(String::as_str), Some("W-59"));

    Ok(())
}

#[laravel::test]
async fn a_search_over_100_characters_is_cut_not_dropped(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let stock = main_location(&s.alpha).await?;
    let long_name = "x".repeat(100);
    let long = product(&s.alpha, &long_name, "LONG-1").await?;
    let other = product(&s.alpha, "Anchor", "ANC").await?;
    receive(&s.alpha, &long, &stock, "1", "1.00").await?;
    receive(&s.alpha, &other, &stock, "1", "1.00").await?;

    // 101 x's are cut to 100 and still find the long name; 101 z's find nothing (not everything).
    let url = format!("/alpha/stock?search={}", "x".repeat(101));
    assert_eq!(
        levels(&app, &s.alpha_user, &url).await,
        [format!("{long_name} @ WH/Stock")]
    );
    let url = format!("/alpha/stock?search={}", "z".repeat(101));
    assert!(levels(&app, &s.alpha_user, &url).await.is_empty());
    let url = format!("/alpha/stock/moves?search={}", "x".repeat(101));
    assert_eq!(rows(&app, &s.alpha_user, &url, "moves").await.len(), 1);
    let url = format!("/alpha/stock/moves?search={}", "z".repeat(5000));
    assert!(rows(&app, &s.alpha_user, &url, "moves").await.is_empty());

    let sheet = stock_level_exports::sheet(
        &s.alpha_user,
        &s.alpha,
        &stock_filters(json!({ "search": "z".repeat(101) })),
    )
    .await?;
    assert!(sheet.rows.is_empty());

    Ok(())
}

#[laravel::test]
async fn searching_moves_by_note_never_finds_betas(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt", "HB-1").await?;
    let alpha_stock = main_location(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    stock::apply(
        &s.beta,
        vec![NewMove::receipt(bolt.id, beta_stock.id, d("3"), Some(d("1"))).with_note("Secret pallet 42")],
    )
    .await?;
    stock::apply(
        &s.alpha,
        vec![NewMove::receipt(bolt.id, alpha_stock.id, d("1"), Some(d("1"))).with_note("Alpha pallet")],
    )
    .await?;

    assert!(
        rows(&app, &s.alpha_user, "/alpha/stock/moves?search=secret", "moves")
            .await
            .is_empty()
    );
    let found = rows(&app, &s.alpha_user, "/alpha/stock/moves?search=pallet", "moves").await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["note"], "Alpha pallet");
    let sheet =
        stock_move_exports::sheet(&s.alpha_user, &s.alpha, &move_filters(json!({ "search": "secret" }))).await?;
    assert!(sheet.rows.is_empty());
    // A move made outside a request names no one: the file says System.
    let sheet =
        stock_move_exports::sheet(&s.alpha_user, &s.alpha, &move_filters(json!({ "search": "pallet" }))).await?;
    let file = file_rows(&sheet, &s.alpha);
    let by = headers(&file)
        .iter()
        .position(|header| header == "By")
        .expect("a By column");
    assert_eq!(file[1][by], Data::String("System".to_owned()));

    Ok(())
}

#[laravel::test]
async fn the_moves_page_says_whether_it_shows_costs(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let clerk = member(&s.alpha, "Cleo Clerk", "cleo@test.test", &["inventory_user"]).await?;
    let manager = member(&s.alpha, "Max Manager", "max@test.test", &["inventory_manager"]).await?;

    assert_eq!(
        page_prop(&app, &clerk, "/alpha/stock/moves", "canSeeCost").await,
        json!(false)
    );
    assert_eq!(
        page_prop(&app, &manager, "/alpha/stock/moves", "canSeeCost").await,
        json!(true)
    );

    Ok(())
}
