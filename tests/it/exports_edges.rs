//! Sprint 7 export: the edges the build's own tests leave open (the 10,000 limit over HTTP on
//! Products, the page and the file agreeing for every sort, Group by, status and filter, crafted
//! query strings, formula-like text in every text column, file names per company, super admins,
//! inactive companies and the `products:edit` rule for the average cost).

use crate::support;

use std::collections::BTreeMap;

use crate::support::{TwoCompanies, join, product, put_in_groups, read_sheet, two_companies, zip_entry};
use app::access::{self, Permission};
use app::audit::{self, Record};
use app::export::{self, Cell, MAX_ROWS, Sheet};
use app::http::handlers::product_exports;
use app::http::handlers::settings::audit_logs::Visible;
use app::http::handlers::settings::{audit_exports, group_exports, user_exports};
use app::models::{AuditLog, Category, Company, CompanyProduct, Group, Product, ProductType, User};
use calamine::Data;
use laravel::db;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const EXPORTS: [&str; 4] = [
    "products/export",
    "settings/users/export",
    "settings/groups/export",
    "settings/audit/export",
];

// --- Helpers ----------------------------------------------------------------------------------

/// Alpha's member manages inventory and administers Alpha: every list, `data:export` and
/// `products:edit`.
async fn exporter() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager", access::ADMINISTRATOR]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager", access::ADMINISTRATOR]).await?;
    Ok(s)
}

fn filters<T: DeserializeOwned>(query: Value) -> T {
    serde_json::from_value(query).expect("valid filters")
}

fn dec(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

fn text(cell: &Cell) -> String {
    match cell {
        Cell::Text(text) => text.clone(),
        Cell::Empty => String::new(),
        other => panic!("expected text, got {other:?}"),
    }
}

fn column(sheet: &Sheet, index: usize) -> Vec<String> {
    sheet.rows.iter().map(|row| text(&row[index])).collect()
}

fn column_named(sheet: &Sheet, header: &str) -> usize {
    sheet
        .columns
        .iter()
        .position(|c| c.header == header)
        .unwrap_or_else(|| panic!("no column {header}"))
}

/// One field of a list page's rows across every page, following its next page links (numbered
/// or cursor), in page order.
async fn page_rows(app: &Application, user: &User, url: &str, rows: &str, field: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut url = url.to_owned();
    loop {
        let response = app.get(&url).acting_as(user).await.assert_inertia();
        let data = response
            .prop(&format!("{rows}.data"))
            .and_then(Value::as_array)
            .cloned()
            .expect("a page of rows");
        values.extend(
            data.iter()
                .map(|row| row[field].as_str().unwrap_or_default().to_owned()),
        );
        match response.prop(&format!("{rows}.next_page_url")).and_then(Value::as_str) {
            Some(next) => {
                let start = next
                    .find("/alpha/")
                    .or_else(|| next.find("/beta/"))
                    .expect("a company path");
                url = next[start..].to_owned();
            }
            None => return values,
        }
    }
}

async fn exported_entries(company: &Company) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id) & AuditLog::event.eq("data.exported"))
        .order_by(AuditLog::id)
        .get()
        .await
}

/// The Filters and Rows of each `data.exported` entry of the company, oldest first.
async fn described(company: &Company) -> laravel::Result<Vec<(String, String)>> {
    Ok(exported_entries(company)
        .await?
        .iter()
        .map(|entry| {
            let value = |field: &str| {
                entry
                    .changes
                    .0
                    .iter()
                    .find(|c| c.field == field)
                    .and_then(|c| c.new.clone())
                    .unwrap_or_default()
            };
            (value("Filters"), value("Rows"))
        })
        .collect())
}

async fn set_overrides(company: &Company, user: &User, overrides: &[(Permission, bool)]) -> laravel::Result<()> {
    let overrides: BTreeMap<Permission, bool> = overrides.iter().copied().collect();
    audit::transaction(async || access::set_overrides(company, user, &overrides).await).await
}

/// Inserts `count` plain stocked products owned by `owner`, named `{prefix} 1..count`.
async fn bulk_products(owner: &Company, prefix: &str, count: i64, active: bool) -> laravel::Result<()> {
    let owner_id = owner.id;
    db::query!(
        "INSERT INTO products (name, sku, product_type, unit_category_id, stock_unit_id, purchase_unit_id, \
         owner_company_id, active, created_at, updated_at) \
         SELECT {prefix} || ' ' || n, {prefix} || '-' || n, 'stocked', 1, 1, 1, {owner_id}, {active}, now(), now() \
         FROM generate_series(1, {count}) AS n"
    )
    .statement()
    .await?;
    Ok(())
}

/// An entry on a record of `record_type` in `company`, labelled so tests can find it.
async fn entry(company: &Company, record_type: &'static str, label: &str, event: &str) -> laravel::Result<()> {
    audit::change(
        Record::new(record_type, company.id, label, Some(company.id)),
        event,
        "Name",
        Some("Old".into()),
        Some("New".into()),
    )
    .await
}

// --- The 10,000 limit over HTTP ---------------------------------------------------------------

#[laravel::test]
async fn products_over_10000_are_refused_over_http_and_log_nothing(app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    bulk_products(&s.alpha, "Bulk", MAX_ROWS as i64, true).await?;
    bulk_products(&s.alpha, "Gone", 1, false).await?;

    // Exactly 10,000 active products still export.
    app.get("/alpha/products/export")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok();
    assert_eq!(
        described(&s.alpha).await?,
        [("No filters".to_owned(), "10000".to_owned())]
    );

    // With the archived one, 10,001: refused, and nothing more is logged.
    app.get("/alpha/products/export?status=all")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_invalid_messages(&[("export", "More than 10,000 rows. Narrow the filters.")]);
    assert_eq!(exported_entries(&s.alpha).await?.len(), 1, "the refusal logs nothing");

    // A plain (non-JSON) request is refused too, never a file.
    let response = app
        .get("/alpha/products/export?status=all")
        .acting_as(&s.alpha_user)
        .await;
    assert_ne!(response.status().as_u16(), 200);
    assert_eq!(exported_entries(&s.alpha).await?.len(), 1);

    Ok(())
}

// --- The file and the page agree ------------------------------------------------------------

/// A small catalog with categories, both types, prices from both sources, a hidden and an
/// archived product.
async fn catalog(s: &TwoCompanies) -> laravel::Result<()> {
    let hardware = create!(Category { name: "Hardware" }).await?;
    let fasteners = create!(Category {
        name: "Fasteners",
        parent_id: Some(hardware.id)
    })
    .await?;
    let tools = create!(Category { name: "Tools" }).await?;

    for n in 0..30 {
        let category = [Some(fasteners.id), Some(hardware.id), Some(tools.id), None][n % 4];
        let product_type = if n % 5 == 0 {
            ProductType::Service
        } else {
            ProductType::Stocked
        };
        // A shared price on a few, in Alpha's currency or in another one (not used in Alpha).
        let (shared, currency) = match n % 6 {
            0 => (Some(dec(&format!("{}.5", 40 - n))), Some("PHP")),
            1 => (Some(dec("9.99")), Some("USD")),
            _ => (None, None),
        };
        let item = create!(Product::factory() {
            // Repeated names, so the id tie-breaker decides.
            name: format!("Item {:02}", n % 25),
            sku: format!("S-{:02}", (n * 7) % 30),
            owner_company: &s.alpha,
            category_id: category,
            product_type: product_type,
            sale_price: shared,
            price_currency: currency,
            active: n != 29,
        })
        .await?;
        if n % 4 == 1 || n == 3 {
            create!(CompanyProduct::factory().for_product(&item) {
                company_id: s.alpha.id,
                sale_price: (n % 4 == 1).then(|| dec(&format!("{n}.25"))),
                active: n != 3,
            })
            .await?;
        }
    }
    Ok(())
}

#[laravel::test]
async fn the_products_file_matches_the_page_for_every_sort_group_status_and_filter(
    app: Application,
) -> laravel::Result<()> {
    let s = exporter().await?;
    catalog(&s).await?;
    let hardware = Category::query()
        .filter(Category::name.eq("Hardware"))
        .first_or_fail()
        .await?;

    let queries = [
        json!({}),
        json!({ "sort": "name" }),
        json!({ "sort": "-name" }),
        json!({ "sort": "sku" }),
        json!({ "sort": "-sku" }),
        json!({ "sort": "price" }),
        json!({ "sort": "-price" }),
        json!({ "group_by": "category" }),
        json!({ "group_by": "category", "sort": "-price" }),
        json!({ "group_by": "type", "sort": "-sku" }),
        json!({ "status": "hidden" }),
        json!({ "status": "archived" }),
        json!({ "status": "all", "sort": "price" }),
        json!({ "category": hardware.id, "sort": "-name" }),
        json!({ "type": "service" }),
        json!({ "search": "item 1", "group_by": "type" }),
    ];
    for query in queries {
        let mut params: Vec<String> = query
            .as_object()
            .expect("an object")
            .iter()
            .map(|(k, v)| format!("{k}={}", v.as_str().map_or_else(|| v.to_string(), str::to_owned)))
            .collect();
        params.push("per_page=25".to_owned());
        let url = format!("/alpha/products?{}", params.join("&")).replace(' ', "%20");
        let mut on_pages = page_rows(&app, &s.alpha_user, &url, "products", "name").await;
        let skus = page_rows(&app, &s.alpha_user, &url, "products", "sku").await;
        on_pages = on_pages
            .into_iter()
            .zip(skus)
            .map(|(n, k)| format!("{n} {k}"))
            .collect();

        let sheet = product_exports::sheet(&s.alpha_user, &s.alpha, &filters(query.clone())).await?;
        let in_file: Vec<String> = sheet
            .rows
            .iter()
            .map(|row| format!("{} {}", text(&row[0]), text(&row[1])))
            .collect();
        assert_eq!(in_file, on_pages, "the file and the page differ for {query}");
    }

    // The statuses the file shows are Alpha's own.
    let all = product_exports::sheet(&s.alpha_user, &s.alpha, &filters(json!({ "status": "all" }))).await?;
    let status = column(&all, column_named(&all, "Status"));
    assert_eq!(status.iter().filter(|s| *s == "Hidden").count(), 1);
    assert_eq!(status.iter().filter(|s| *s == "Archived").count(), 1);
    // A USD shared price never shows as a PHP price; a PHP one reads "Shared".
    let price_from = column(&all, column_named(&all, "Price from"));
    assert!(price_from.iter().any(|p| p == "Shared"));
    assert!(price_from.iter().any(|p| p == "This company"));
    let price = column_named(&all, "Sale price (PHP)");
    for row in &all.rows {
        if row[1] == Cell::Text("S-07".to_owned()) {
            // n = 1: USD shared price, and Alpha's own 1.25.
            assert_eq!(row[price], Cell::Price(dec("1.25")));
        }
    }

    Ok(())
}

#[laravel::test]
async fn group_by_category_without_any_category_still_exports(app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    product(&s.alpha, "Bolt", "B-1").await?;

    app.get("/alpha/products/export?group_by=category")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok();
    assert_eq!(
        described(&s.alpha).await?,
        [("grouped by Category".to_owned(), "1".to_owned())]
    );

    Ok(())
}

#[laravel::test]
async fn an_export_with_no_matching_rows_downloads_a_header_only_file(app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    product(&s.alpha, "Bolt", "B-1").await?;

    for path in [
        "products/export?search=nothing-matches",
        "settings/users/export?search=nothing-matches",
        "settings/groups/export?search=nothing-matches",
        "settings/audit/export?event=nothing.matches",
    ] {
        app.get(format!("/alpha/{path}"))
            .acting_as(&s.alpha_user)
            .header("accept", "application/json")
            .await
            .assert_ok();
    }
    let rows: Vec<String> = described(&s.alpha).await?.into_iter().map(|(_, rows)| rows).collect();
    assert_eq!(rows, ["0", "0", "0", "0"]);

    let sheet = product_exports::sheet(&s.alpha_user, &s.alpha, &filters(json!({ "search": "zzz" }))).await?;
    let bytes = export::workbook(&sheet, &export::timezone(&s.alpha))?;
    assert_eq!(read_sheet(&bytes).len(), 1, "only the header row");

    Ok(())
}

// --- Crafted query strings --------------------------------------------------------------------

#[laravel::test]
async fn crafted_params_are_dropped_like_on_the_page(app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    product(&s.alpha, "Bolt", "B-1").await?;
    product(&s.alpha, "Nut", "N-1").await?;
    let long = "x".repeat(101);

    for path in [
        "products/export?sort=bogus&group_by=evil&per_page=1000000&status=deleted&category=abc&type=x".to_owned(),
        "products/export?page=-1".to_owned(),
        "settings/users/export?sort=email&group=abc&per_page=99999".to_owned(),
        "settings/groups/export?group_by=name&app=bogus&per_page=0".to_owned(),
        "settings/audit/export?user=abc&from=not-a-date&to=2027-02-30&cursor=zzz".to_owned(),
    ] {
        app.get(format!("/alpha/{path}"))
            .acting_as(&s.alpha_user)
            .header("accept", "application/json")
            .await
            .assert_ok();
    }
    let filters_text: Vec<String> = described(&s.alpha).await?.into_iter().map(|(f, _)| f).collect();
    assert_eq!(filters_text, ["No filters"; 5], "every bad parameter is dropped");
    let products = exported_entries(&s.alpha).await?;
    assert_eq!(products[0].changes.0[2].new.as_deref(), Some("2"), "all products");

    // A search over 100 characters is cut to 100, as the list cuts it, never dropped.
    app.get(format!("/alpha/products/export?search={long}"))
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok();
    let last = described(&s.alpha).await?.pop().expect("an export entry");
    assert_eq!(last, (format!("Search \"{}\"", "x".repeat(100)), "0".to_owned()));

    // Text that looks like SQL is just a search.
    app.get("/alpha/products/export?search=%27%3B%20drop%20table%20products%3B%20--")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok();
    assert_eq!(Product::query().count().await?, 2);

    Ok(())
}

// --- Filters in words -------------------------------------------------------------------------

#[laravel::test]
async fn the_products_filters_read_in_words(app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    let hardware = create!(Category { name: "Hardware" }).await?;
    let fasteners = create!(Category {
        name: "Fasteners",
        parent_id: Some(hardware.id)
    })
    .await?;

    for url in [
        format!(
            "products/export?search=bolt&category={}&type=stocked&status=archived&group_by=category&sort=price",
            fasteners.id
        ),
        "products/export?status=active&sort=-price&group_by=type".to_owned(),
        "products/export?status=hidden&sort=name".to_owned(),
        "products/export?status=all&sort=sku&type=service".to_owned(),
        "products/export?category=999999".to_owned(),
    ] {
        app.get(format!("/alpha/{url}"))
            .acting_as(&s.alpha_user)
            .header("accept", "application/json")
            .await
            .assert_ok();
    }

    let filters_text: Vec<String> = described(&s.alpha).await?.into_iter().map(|(f, _)| f).collect();
    assert_eq!(
        filters_text,
        [
            "Search \"bolt\"; Category Hardware / Fasteners; Type Stocked; Status Archived; grouped by Category; \
             sorted by Price (low–high)",
            "grouped by Type; sorted by Price (high–low)",
            "Status Hidden; sorted by Name (A–Z)",
            "Type Service; Status All; sorted by SKU (A–Z)",
            "Category #999999",
        ]
    );

    Ok(())
}

// --- File names, caching ----------------------------------------------------------------------

#[laravel::test]
async fn each_companys_files_are_named_after_its_code_and_its_own_date(app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    let york = create!(Company::factory() { name: "York", code: "york", timezone: "America/New_York" }).await?;
    access::create_default_groups(&york).await?;
    app::stock::create_main_warehouse(&york).await?;
    let yuri = create!(User::factory() { name: "Yuri York", email: "yuri@york.test" }).await?;
    join(&york, &yuri).await?;
    put_in_groups(&york, &yuri, &["inventory_manager", access::ADMINISTRATOR]).await?;
    // 02:30 UTC on April 1st: still March 31st in New York, April 1st in Manila.
    app.travel_to("2027-04-01T02:30:00Z".parse::<Timestamp>().unwrap());

    for (user, code, date) in [(&s.beta_user, "beta", "2027-04-01"), (&yuri, "york", "2027-03-31")] {
        for (path, list) in EXPORTS.iter().zip(["products", "users", "groups", "audit-log"]) {
            app.get(format!("/{code}/{path}"))
                .acting_as(user)
                .header("accept", "application/json")
                .await
                .assert_ok()
                .assert_download(&format!("{list}-{code}-{date}.xlsx"))
                .assert_header("cache-control", "no-store")
                .assert_header_contains("content-type", "spreadsheetml");
        }
    }
    assert_eq!(exported_entries(&s.beta).await?.len(), 4);
    assert_eq!(exported_entries(&york).await?.len(), 4);
    assert!(exported_entries(&s.alpha).await?.is_empty());

    Ok(())
}

// --- Formula-like text ------------------------------------------------------------------------

#[laravel::test]
async fn formula_like_text_stays_text_in_every_column_of_every_export(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let evil_owner = create!(Company::factory() { name: "=HYPERLINK(\"x\")", code: "evil" }).await?;
    access::create_default_groups(&evil_owner).await?;
    app::stock::create_main_warehouse(&evil_owner).await?;
    let admin = create!(User::factory() { name: "=1+1", email: "+cmd@evil.test" }).await?;
    join(&s.alpha, &admin).await?;
    put_in_groups(&s.alpha, &admin, &["inventory_manager", access::ADMINISTRATOR]).await?;
    let category = create!(Category { name: "-2+3" }).await?;
    create!(Product::factory() {
        name: "=SUM(A1:A9)",
        sku: "+12",
        barcode: Some("@A1"),
        owner_company: &evil_owner,
        category_id: Some(category.id),
    })
    .await?;
    audit::transaction(async || {
        create!(Group {
            company_id: s.alpha.id,
            name: "=cmd|' /C calc'!A0",
            level: 0
        })
        .await
    })
    .await?;
    audit::act_as(&admin);
    audit::change(
        Record::new("product", 1, "=A1", Some(evil_owner.id)).owned_by(s.alpha.id),
        "updated",
        "=Field",
        Some("=old()".into()),
        Some("+new".into()),
    )
    .await?;
    // A search that looks like a formula lands in the Filters of the history entry.
    app.get("/alpha/products/export?search=%3D1%2B1")
        .acting_as(&admin)
        .header("accept", "application/json")
        .await
        .assert_ok();

    let sheets = [
        product_exports::sheet(&admin, &s.alpha, &filters(json!({}))).await?,
        user_exports::sheet(&s.alpha, &filters(json!({}))).await?,
        group_exports::sheet(&s.alpha, &filters(json!({}))).await?,
        audit_exports::sheet(&s.alpha, &filters(json!({})), Visible::ALL).await?,
    ];
    for sheet in &sheets {
        let bytes = export::workbook(sheet, &export::timezone(&s.alpha))?;
        let xml = zip_entry(&bytes, "xl/worksheets/sheet1.xml");
        assert!(
            !xml.contains("<f>") && !xml.contains("<f "),
            "{}: no formulas",
            sheet.name
        );
        let rows = read_sheet(&bytes);
        for (row, cells) in rows.iter().enumerate().skip(1) {
            for (col, cell) in sheet.rows[row - 1].iter().enumerate() {
                if let Cell::Text(expected) = cell
                    && !expected.is_empty()
                {
                    assert_eq!(
                        rows[row].get(col),
                        Some(&Data::String(expected.clone())),
                        "{} row {row} col {col}",
                        sheet.name
                    );
                }
            }
            assert!(!cells.is_empty());
        }
    }

    let all_text: Vec<String> = sheets
        .iter()
        .flat_map(|sheet| sheet.rows.iter().flatten())
        .filter_map(|cell| match cell {
            Cell::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    for expected in [
        "=SUM(A1:A9)",
        "+12",
        "@A1",
        "-2+3",
        "=HYPERLINK(\"x\")",
        "=1+1",
        "+cmd@evil.test",
        "=cmd|' /C calc'!A0",
        "=A1",
        "=Field: =old() → +new",
    ] {
        assert!(all_text.iter().any(|t| t == expected), "{expected} reaches a file");
    }
    assert!(
        all_text.iter().any(|t| t.contains("Filters: Search \"=1+1\"")),
        "the export entry's filters show in the Audit log file"
    );

    Ok(())
}

// --- Users, Groups, Audit log: same rows as their pages ---------------------------------------

#[laravel::test]
async fn the_users_export_matches_the_page_with_a_group_filter_and_the_default_sort(
    app: Application,
) -> laravel::Result<()> {
    let s = exporter().await?;
    for n in 0..30 {
        let member =
            create!(User::factory() { name: format!("Zed {:02}", 29 - n), email: format!("z{n}@alpha.test") }).await?;
        join(&s.alpha, &member).await?;
        if n % 2 == 0 {
            put_in_groups(&s.alpha, &member, &["sales_manager"]).await?;
        }
    }
    let sales_manager = support::group(&s.alpha, "sales_manager").await?;

    for query in [
        json!({}),
        json!({ "sort": "name" }),
        json!({ "group": sales_manager.id }),
        json!({ "group": sales_manager.id, "sort": "-name", "search": "zed 1" }),
        json!({ "search": "ALPHA.TEST" }),
    ] {
        let mut params: Vec<String> = query
            .as_object()
            .expect("an object")
            .iter()
            .map(|(k, v)| format!("{k}={}", v.as_str().map_or_else(|| v.to_string(), str::to_owned)))
            .collect();
        params.push("per_page=25".to_owned());
        let url = format!("/alpha/settings/users?{}", params.join("&")).replace(' ', "%20");
        let on_pages = page_rows(&app, &s.alpha_user, &url, "users", "email").await;
        let sheet = user_exports::sheet(&s.alpha, &filters(query.clone())).await?;
        assert_eq!(column(&sheet, 1), on_pages, "the file and the page differ for {query}");
    }
    let grouped = user_exports::sheet(&s.alpha, &filters(json!({ "group": sales_manager.id }))).await?;
    assert_eq!(grouped.rows.len(), 15);

    Ok(())
}

#[laravel::test]
async fn the_users_groups_column_never_lists_another_companys_groups(_app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    // Mia is in Beta too, with Beta-only access.
    join(&s.beta, &s.alpha_user).await?;
    put_in_groups(&s.beta, &s.alpha_user, &["sales_manager", "purchase_user"]).await?;

    let sheet = user_exports::sheet(&s.alpha, &filters(json!({}))).await?;
    let mia = sheet
        .rows
        .iter()
        .find(|row| text(&row[1]) == "mia@member.test")
        .expect("Mia's row");
    assert_eq!(text(&mia[2]), "Inventory: Manager, Settings: Administrator");

    Ok(())
}

#[laravel::test]
async fn the_groups_export_matches_the_page_with_search_app_and_group_by_across_pages(
    app: Application,
) -> laravel::Result<()> {
    let s = exporter().await?;
    audit::transaction(async || {
        for n in 0..30 {
            let app_key = ["sales", "inventory", "purchase"][n % 3];
            create!(Group {
                company_id: s.alpha.id,
                name: format!("Team {:02}", 29 - n),
                app: Some(app_key),
                level: i32::try_from(n % 4).unwrap_or(0),
            })
            .await?;
        }
        create!(Group {
            company_id: s.alpha.id,
            name: "Loose team",
            level: 0
        })
        .await?;
        Ok(())
    })
    .await?;

    for query in [
        json!({}),
        json!({ "group_by": "app" }),
        json!({ "search": "team" }),
        json!({ "search": "sales" }),
        json!({ "app": "inventory", "group_by": "app" }),
    ] {
        let mut params: Vec<String> = query
            .as_object()
            .expect("an object")
            .iter()
            .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or_default()))
            .collect();
        params.push("per_page=25".to_owned());
        let url = format!("/alpha/settings/groups?{}", params.join("&"));
        let on_pages = page_rows(&app, &s.alpha_user, &url, "groups", "name").await;
        let sheet = group_exports::sheet(&s.alpha, &filters(query.clone())).await?;
        assert_eq!(column(&sheet, 1), on_pages, "the file and the page differ for {query}");
    }

    // Beta's groups never show, whatever the filter.
    let all = group_exports::sheet(&s.alpha, &filters(json!({}))).await?;
    assert_eq!(
        all.rows.len() as u64,
        Group::query().filter(Group::company_id.eq(s.alpha.id)).count().await?
    );
    let loose = all
        .rows
        .iter()
        .find(|row| text(&row[1]) == "Loose team")
        .expect("the group outside an app");
    assert_eq!(text(&loose[0]), "", "no app");

    Ok(())
}

#[laravel::test]
async fn the_audit_export_matches_the_page_for_each_filter_and_the_companys_day(
    app: Application,
) -> laravel::Result<()> {
    let s = exporter().await?;
    let ana = create!(User::factory() { name: "Ana Actor", email: "ana@actor.test" }).await?;

    // 15:59 UTC is 23:59 on March 31st in Manila; 16:00 UTC is already April 1st.
    for (at, actor, record_type, label, event) in [
        (
            "2027-03-31T15:59:00Z",
            &s.alpha_user,
            "company",
            "Late March",
            "updated",
        ),
        ("2027-03-31T16:00:00Z", &ana, "company", "Early April", "updated"),
        ("2027-04-01T10:00:00Z", &ana, "product", "April product", "created"),
        ("2027-04-02T16:00:00Z", &s.alpha_user, "company", "April 3rd", "updated"),
    ] {
        app.travel_to(at.parse::<Timestamp>().unwrap());
        audit::act_as(actor);
        entry(&s.alpha, record_type, label, event).await?;
    }
    audit::act_as(&s.beta_user);
    entry(&s.beta, "company", "Beta on April 1st", "updated").await?;

    let cases = [
        (
            json!({ "from": "2027-04-01", "to": "2027-04-01" }),
            vec!["April product", "Early April"],
        ),
        (json!({ "from": "2027-03-31", "to": "2027-03-31" }), vec!["Late March"]),
        (json!({ "from": "2027-04-02" }), vec!["April 3rd"]),
        (json!({ "user": ana.id }), vec!["April product", "Early April"]),
        (
            json!({ "user": s.alpha_user.id, "event": "updated" }),
            vec!["April 3rd", "Late March"],
        ),
        (
            json!({ "record_type": "product", "event": "created" }),
            vec!["April product"],
        ),
        (json!({ "user": s.beta_user.id }), vec![]),
    ];
    for (query, expected) in cases {
        let params: Vec<String> = query
            .as_object()
            .expect("an object")
            .iter()
            .map(|(k, v)| format!("{k}={}", v.as_str().map_or_else(|| v.to_string(), str::to_owned)))
            .collect();
        let url = format!("/alpha/settings/audit?{}", params.join("&"));
        let on_page = page_rows(&app, &s.alpha_user, &url, "entries", "recordLabel").await;
        let sheet = audit_exports::sheet(&s.alpha, &filters(query.clone()), Visible::ALL).await?;
        let in_file = column(&sheet, 4);
        assert_eq!(in_file, on_page, "the file and the page differ for {query}");
        assert_eq!(in_file, expected, "{query}");
    }

    Ok(())
}

#[laravel::test]
async fn betas_edits_to_its_own_products_never_reach_alphas_audit_export(_app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    audit::act_as(&s.beta_user);
    audit::change(
        Record::new("product", 7, "Beta's bolt", Some(s.beta.id)).owned_by(s.beta.id),
        "updated",
        "Barcode",
        None,
        Some("999".into()),
    )
    .await?;

    let alpha = audit_exports::sheet(&s.alpha, &filters(json!({})), Visible::ALL).await?;
    assert!(!column(&alpha, 4).contains(&"Beta's bolt".to_owned()));
    let beta = audit_exports::sheet(&s.beta, &filters(json!({})), Visible::ALL).await?;
    assert!(column(&beta, 4).contains(&"Beta's bolt".to_owned()));

    Ok(())
}

// --- Who may export ---------------------------------------------------------------------------

#[laravel::test]
async fn a_super_admin_exports_any_company_without_being_a_member(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let root = create!(User::factory() { name: "Root", email: "root@super.test", is_super_admin: true }).await?;
    let bolt = product(&s.beta, "Bolt", "B-1").await?;
    create!(CompanyProduct::factory().for_product(&bolt) {
        company_id: s.beta.id,
        average_cost: dec("2.5"),
    })
    .await?;

    for path in EXPORTS {
        app.get(format!("/beta/{path}"))
            .acting_as(&root)
            .header("accept", "application/json")
            .await
            .assert_ok();
    }
    let entries = exported_entries(&s.beta).await?;
    assert_eq!(entries.len(), 4);
    assert!(
        entries
            .iter()
            .all(|e| e.user_id == Some(root.id) && e.user_name == "Root")
    );

    // And sees the average cost.
    let sheet = product_exports::sheet(&root, &s.beta, &filters(json!({}))).await?;
    let cost = column_named(&sheet, "Average cost (PHP)");
    assert_eq!(sheet.rows[0][cost], Cell::Price(dec("2.5")));

    Ok(())
}

#[laravel::test]
async fn an_inactive_or_unknown_company_has_no_exports(app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    let root = create!(User::factory() { name: "Root", email: "root@super.test", is_super_admin: true }).await?;
    let closed = create!(Company::factory() { name: "Closed", code: "closed", is_active: false }).await?;
    access::create_default_groups(&closed).await?;
    app::stock::create_main_warehouse(&closed).await?;
    join(&closed, &s.alpha_user).await?;
    put_in_groups(&closed, &s.alpha_user, &["inventory_manager", access::ADMINISTRATOR]).await?;

    for path in EXPORTS {
        for user in [&s.alpha_user, &root] {
            app.get(format!("/closed/{path}"))
                .acting_as(user)
                .header("accept", "application/json")
                .await
                .assert_not_found();
            app.get(format!("/nowhere/{path}"))
                .acting_as(user)
                .header("accept", "application/json")
                .await
                .assert_not_found();
        }
        // A non-member gets 403 for a company that exists.
        app.get(format!("/beta/{path}"))
            .acting_as(&s.alpha_user)
            .header("accept", "application/json")
            .await
            .assert_forbidden();
    }
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::event.eq("data.exported"))
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn a_denied_data_export_beats_the_manager_group_on_products(app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    set_overrides(&s.alpha, &s.alpha_user, &[(Permission::DataExport, false)]).await?;
    for path in EXPORTS {
        app.get(format!("/alpha/{path}"))
            .acting_as(&s.alpha_user)
            .header("accept", "application/json")
            .await
            .assert_forbidden();
    }

    // Granted alone on top of a Viewer, every list's export opens with its view permission.
    let viewer = create!(User::factory() { name: "Vic Viewer", email: "vic@viewer.test" }).await?;
    join(&s.alpha, &viewer).await?;
    put_in_groups(&s.alpha, &viewer, &["viewer"]).await?;
    app.get("/alpha/products/export")
        .acting_as(&viewer)
        .header("accept", "application/json")
        .await
        .assert_forbidden();
    set_overrides(&s.alpha, &viewer, &[(Permission::DataExport, true)]).await?;
    app.get("/alpha/products/export")
        .acting_as(&viewer)
        .header("accept", "application/json")
        .await
        .assert_ok();
    assert_eq!(exported_entries(&s.alpha).await?.len(), 1);

    Ok(())
}

/// A member of Alpha in these groups, with these overrides. Each case needs its own user: a user's
/// permissions load once per request, and a test is one long "request".
async fn alpha_member(
    s: &TwoCompanies,
    email: &str,
    groups: &[&str],
    overrides: &[(Permission, bool)],
) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Case", email: email }).await?;
    join(&s.alpha, &user).await?;
    put_in_groups(&s.alpha, &user, groups).await?;
    set_overrides(&s.alpha, &user, overrides).await?;
    Ok(user)
}

#[laravel::test]
async fn the_average_cost_follows_products_edit_not_the_group(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;
    create!(CompanyProduct::factory().for_product(&bolt) {
        company_id: s.alpha.id,
        average_cost: dec("3.3333"),
    })
    .await?;
    let has_cost = |sheet: &Sheet| sheet.columns.iter().any(|c| c.header.starts_with("Average cost"));

    // A Sales Manager granted products:edit sees it.
    let granted = alpha_member(
        &s,
        "granted@case.test",
        &["sales_manager"],
        &[(Permission::ProductsEdit, true)],
    )
    .await?;
    let sheet = product_exports::sheet(&granted, &s.alpha, &filters(json!({}))).await?;
    assert!(has_cost(&sheet));

    // An Inventory Manager denied it doesn't.
    let denied = alpha_member(
        &s,
        "denied@case.test",
        &["inventory_manager"],
        &[(Permission::ProductsEdit, false)],
    )
    .await?;
    let sheet = product_exports::sheet(&denied, &s.alpha, &filters(json!({}))).await?;
    assert!(!has_cost(&sheet));
    assert!(!sheet.rows[0].contains(&Cell::Price(dec("3.3333"))));

    // products:edit in Beta doesn't show Alpha's cost.
    let elsewhere = alpha_member(&s, "elsewhere@case.test", &["sales_manager"], &[]).await?;
    join(&s.beta, &elsewhere).await?;
    put_in_groups(&s.beta, &elsewhere, &["inventory_manager"]).await?;
    let sheet = product_exports::sheet(&elsewhere, &s.alpha, &filters(json!({}))).await?;
    assert!(!has_cost(&sheet));

    Ok(())
}

#[laravel::test]
async fn each_export_writes_one_entry_whose_row_count_matches_the_file(app: Application) -> laravel::Result<()> {
    let s = exporter().await?;
    for n in 0..3 {
        product(&s.alpha, &format!("Bolt {n}"), &format!("B-{n}")).await?;
    }

    for _ in 0..2 {
        app.get("/alpha/products/export?search=bolt")
            .acting_as(&s.alpha_user)
            .header("accept", "application/json")
            .await
            .assert_ok();
    }
    assert_eq!(
        described(&s.alpha).await?,
        [
            ("Search \"bolt\"".to_owned(), "3".to_owned()),
            ("Search \"bolt\"".to_owned(), "3".to_owned()),
        ]
    );
    let sheet = product_exports::sheet(&s.alpha_user, &s.alpha, &filters(json!({ "search": "bolt" }))).await?;
    assert_eq!(sheet.rows.len(), 3);
    // The entry is on the company record, shown in its log, and in no other company's.
    let entries = exported_entries(&s.alpha).await?;
    assert!(
        entries
            .iter()
            .all(|e| e.record_type == "company" && e.record_id == s.alpha.id)
    );
    assert!(
        entries
            .iter()
            .all(|e| e.owner_company_id.is_none() || e.owner_company_id == Some(s.alpha.id))
    );
    assert!(exported_entries(&s.beta).await?.is_empty());

    Ok(())
}
