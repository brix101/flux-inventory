use crate::support::{TwoCompanies, assert_cannot_reach, join, put_in_groups, read_sheet, two_companies};
use app::export;
use app::http::handlers::product_exports;
use app::models::{Company, CompanyProduct, Product, User};
use calamine::Data;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn dec(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// Alpha's member manages inventory there (`products:edit`); Alpha also has a sales manager
/// (`products:view` and `data:export`, no `products:edit`). Beta's member manages Beta.
struct Setup {
    s: TwoCompanies,
    seller: User,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager"]).await?;
    let seller = create!(User::factory() { name: "Sam Seller", email: "sam@seller.test" }).await?;
    join(&s.alpha, &seller).await?;
    put_in_groups(&s.alpha, &seller, &["sales_manager"]).await?;
    Ok(Setup { s, seller })
}

/// "Anchor" (owned by Beta, with a barcode and settings in both companies) and "Bolt" (owned by
/// Alpha, no settings anywhere).
async fn catalog(s: &TwoCompanies) -> laravel::Result<(Product, Product)> {
    let anchor = create!(Product::factory() {
        name: "Anchor",
        sku: "A-1",
        barcode: Some("4006381333931".to_owned()),
        owner_company: &s.beta,
    })
    .await?;
    let bolt = create!(Product::factory() { name: "Bolt", sku: "B-1", owner_company: &s.alpha }).await?;
    create!(CompanyProduct::factory().for_product(&anchor) {
        company_id: s.alpha.id,
        sale_price: Some(dec("1.5")),
        average_cost: dec("3.3333"),
        reorder_level: Some(dec("12.5")),
    })
    .await?;
    create!(CompanyProduct::factory().for_product(&anchor) {
        company_id: s.beta.id,
        average_cost: dec("9.8765"),
        reorder_level: Some(dec("7")),
    })
    .await?;
    Ok((anchor, bolt))
}

async fn rows(app: &Application, user: &User, url: &str) -> Vec<Value> {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("products").cloned().expect("products")["data"]
        .as_array()
        .cloned()
        .expect("rows")
}

fn row<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no row {name}"))
}

#[laravel::test]
async fn rows_carry_the_average_cost_only_with_products_edit(app: Application) -> laravel::Result<()> {
    let Setup { s, seller } = setup().await?;
    catalog(&s).await?;

    let manager = rows(&app, &s.alpha_user, "/alpha/products").await;
    assert_eq!(row(&manager, "Anchor")["averageCost"], "3.3333");
    // Without settings here the cost is 0.0000, as on the product page.
    assert_eq!(row(&manager, "Bolt")["averageCost"], "0.0000");

    let sales = rows(&app, &seller, "/alpha/products").await;
    for row in &sales {
        let fields = row.as_object().expect("a row");
        assert!(!fields.contains_key("averageCost"), "no average cost key: {row}");
    }

    Ok(())
}

#[laravel::test]
async fn every_row_has_its_barcode_owner_and_reorder_level(app: Application) -> laravel::Result<()> {
    let Setup { s, seller } = setup().await?;
    catalog(&s).await?;

    for user in [&s.alpha_user, &seller] {
        let rows = rows(&app, user, "/alpha/products").await;
        let anchor = row(&rows, "Anchor");
        assert_eq!(anchor["barcode"], "4006381333931");
        assert_eq!(anchor["owner"], "Beta");
        assert_eq!(anchor["reorderLevel"], "12.500");

        let bolt = row(&rows, "Bolt");
        assert_eq!(bolt["barcode"], Value::Null);
        assert_eq!(bolt["owner"], "Alpha");
        let fields = bolt.as_object().expect("a row");
        assert_eq!(
            fields.get("reorderLevel"),
            Some(&Value::Null),
            "reorder level is null, not left out"
        );
    }

    Ok(())
}

#[laravel::test]
async fn betas_reorder_level_and_cost_never_show_in_alphas_rows(app: Application) -> laravel::Result<()> {
    let Setup { s, .. } = setup().await?;
    let anchor = create!(Product::factory() { name: "Anchor", sku: "A-1", owner_company: &s.beta }).await?;
    create!(CompanyProduct::factory().for_product(&anchor) {
        company_id: s.beta.id,
        average_cost: dec("9.8765"),
        reorder_level: Some(dec("7")),
    })
    .await?;

    let alpha = rows(&app, &s.alpha_user, "/alpha/products").await;
    assert_eq!(row(&alpha, "Anchor")["reorderLevel"], Value::Null);
    assert_eq!(row(&alpha, "Anchor")["averageCost"], "0.0000");

    let beta = rows(&app, &s.beta_user, "/beta/products").await;
    assert_eq!(row(&beta, "Anchor")["reorderLevel"], "7.000");
    assert_eq!(row(&beta, "Anchor")["averageCost"], "9.8765");

    // An Alpha-only member never reaches Beta's list.
    assert_cannot_reach(&app, &s.alpha_user, "/beta/products").await;

    Ok(())
}

/// The Products export's cells as `user` gets them in `company`, read back from the file.
async fn file(user: &User, company: &Company) -> laravel::Result<Vec<Vec<Data>>> {
    let filters = serde_json::from_value(json!({})).expect("product filters");
    let sheet = product_exports::sheet(user, company, &filters).await?;
    Ok(read_sheet(&export::workbook(&sheet, &export::timezone(company))?))
}

fn text(value: &str) -> Data {
    Data::String(value.to_owned())
}

#[laravel::test]
async fn the_products_file_is_unchanged_with_and_without_products_edit(_app: Application) -> laravel::Result<()> {
    let Setup { s, seller } = setup().await?;
    catalog(&s).await?;
    let currency = &s.alpha.currency;

    assert_eq!(
        file(&s.alpha_user, &s.alpha).await?,
        vec![
            vec![
                text("Name"),
                text("SKU"),
                text("Barcode"),
                text("Category"),
                text("Type"),
                text("Stock unit"),
                text(&format!("Sale price ({currency})")),
                text("Price from"),
                text("Reorder level"),
                text(&format!("Average cost ({currency})")),
                text("Status"),
                text("Owner"),
            ],
            vec![
                text("Anchor"),
                text("A-1"),
                text("4006381333931"),
                Data::Empty,
                text("Stocked"),
                text("pcs"),
                Data::Float(1.5),
                text("This company"),
                Data::Float(12.5),
                Data::Float(3.3333),
                text("Active"),
                text("Beta"),
            ],
            vec![
                text("Bolt"),
                text("B-1"),
                Data::Empty,
                Data::Empty,
                text("Stocked"),
                text("pcs"),
                Data::Empty,
                Data::Empty,
                Data::Empty,
                Data::Float(0.0),
                text("Active"),
                text("Alpha"),
            ],
        ]
    );

    assert_eq!(
        file(&seller, &s.alpha).await?,
        vec![
            vec![
                text("Name"),
                text("SKU"),
                text("Barcode"),
                text("Category"),
                text("Type"),
                text("Stock unit"),
                text(&format!("Sale price ({currency})")),
                text("Price from"),
                text("Reorder level"),
                text("Status"),
                text("Owner"),
            ],
            vec![
                text("Anchor"),
                text("A-1"),
                text("4006381333931"),
                Data::Empty,
                text("Stocked"),
                text("pcs"),
                Data::Float(1.5),
                text("This company"),
                Data::Float(12.5),
                text("Active"),
                text("Beta"),
            ],
            vec![
                text("Bolt"),
                text("B-1"),
                Data::Empty,
                Data::Empty,
                text("Stocked"),
                text("pcs"),
                Data::Empty,
                Data::Empty,
                Data::Empty,
                text("Active"),
                text("Alpha"),
            ],
        ]
    );

    Ok(())
}

#[laravel::test]
async fn an_empty_list_still_loads_its_rows(app: Application) -> laravel::Result<()> {
    let Setup { s, .. } = setup().await?;

    assert!(rows(&app, &s.alpha_user, "/alpha/products").await.is_empty());

    Ok(())
}

/// The `products` prop as a partial reload sends it (the browser's request, made by hand).
async fn partial_rows(app: &Application, user: &User, version: &str) -> Vec<Value> {
    let response = app
        .get("/alpha/products")
        .acting_as(user)
        .header("x-inertia", "true")
        .header("x-inertia-version", version)
        .header("x-inertia-partial-component", "products/Index")
        .header("x-inertia-partial-data", "products")
        .await;
    let page = response.assert_ok().json();
    page["props"]["products"]["data"].as_array().cloned().expect("rows")
}

#[laravel::test]
async fn a_partial_reload_of_the_rows_still_leaves_out_the_average_cost(app: Application) -> laravel::Result<()> {
    let Setup { s, seller } = setup().await?;
    catalog(&s).await?;
    let version = {
        let response = app.get("/alpha/products").acting_as(&seller).await;
        response.assert_ok().assert_inertia().page().version.clone()
    };

    let sales = partial_rows(&app, &seller, &version).await;
    assert_eq!(sales.len(), 2);
    for row in &sales {
        let fields = row.as_object().expect("a row");
        assert!(!fields.contains_key("averageCost"), "no average cost key: {row}");
    }

    let manager = partial_rows(&app, &s.alpha_user, &version).await;
    assert_eq!(row(&manager, "Anchor")["averageCost"], "3.3333");

    Ok(())
}
