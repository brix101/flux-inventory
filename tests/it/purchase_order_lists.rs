//! Sprint 14 slice 6, the Purchase orders list: this company's POs only, search, filters, Group
//! by, sorting, numbered pages and the export.

use crate::support::{
    TwoCompanies, member_in, po_line, product, purchase_order, put_in_groups, read_sheet, set_po_state, supplier,
    two_companies,
};
use app::export;
use app::http::handlers::purchase_order_exports;
use app::models::{AuditLog, Company, Partner, PoState, Product, PurchaseOrder, User};
use app::purchase_order_list::{self, PurchaseOrderListQuery};
use calamine::Data;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Both members manage purchasing (view, create, export) in their own company; Alpha buys from
/// Acme Supply and Bolt Works, Beta from Beta Only Supply.
struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt_works: Partner,
    beta_only: Partner,
    bolt: Product,
    nut: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    for (company, user) in [(&s.alpha, &s.alpha_user), (&s.beta, &s.beta_user)] {
        put_in_groups(company, user, &["purchase_manager"]).await?;
    }
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt_works = supplier(&s.alpha, "Bolt Works").await?;
    let beta_only = supplier(&s.beta, "Beta Only Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    Ok(Setup {
        s,
        acme,
        bolt_works,
        beta_only,
        bolt,
        nut,
    })
}

/// A draft PO in `company` of one line of `product`: `quantity` at `price`.
async fn order(
    company: &Company,
    supplier: &Partner,
    creator: &User,
    product: &Product,
    quantity: &str,
    price: &str,
) -> laravel::Result<PurchaseOrder> {
    purchase_order(company, supplier, creator, vec![po_line(product, quantity, price)]).await
}

async fn page(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let mut props = json!({});
    for key in [
        "purchaseOrders",
        "groups",
        "filters",
        "states",
        "suppliers",
        "productFilter",
        "canCreate",
    ] {
        props[key] = page.prop(key).cloned().unwrap_or(Value::Null);
    }
    props
}

fn column(rows: &Value, key: &str) -> Vec<String> {
    rows.as_array()
        .expect("a list")
        .iter()
        .map(|row| row[key].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The PO numbers on the list page, in page order.
async fn listed(app: &Application, user: &User, url: &str) -> Vec<String> {
    column(&page(app, user, url).await["purchaseOrders"]["data"], "number")
}

fn query(value: Value) -> PurchaseOrderListQuery {
    serde_json::from_value(value).expect("list query")
}

/// The export's rows in `company`, header first.
async fn export_rows(company: &Company, value: Value) -> laravel::Result<Vec<Vec<Data>>> {
    let sheet = purchase_order_exports::sheet(company, &query(value), None).await?;
    let bytes = export::workbook(&sheet, &export::timezone(company))?;
    Ok(read_sheet(&bytes))
}

fn first_column(rows: &[Vec<Data>]) -> Vec<String> {
    rows[1..].iter().map(|row| row[0].to_string()).collect()
}

// --- The list ------------------------------------------------------------------------------

#[laravel::test]
async fn the_list_shows_this_companys_pos_newest_first(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let first = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "3", "0.3333").await?;
    let second = order(&t.s.alpha, &t.bolt_works, &t.s.alpha_user, &t.nut, "10", "12.5").await?;
    order(&t.s.beta, &t.beta_only, &t.s.beta_user, &t.bolt, "1", "99").await?;

    let props = page(&app, &t.s.alpha_user, "/alpha/purchase-orders").await;
    let rows = &props["purchaseOrders"]["data"];
    assert_eq!(column(rows, "number"), [second.number.clone(), first.number.clone()]);
    assert_eq!(column(rows, "supplier"), ["Bolt Works", "Acme Supply"]);
    assert_eq!(rows[1]["total"], "1.00");
    assert_eq!(rows[0]["total"], "125.00");
    assert_eq!(rows[0]["state"], "draft");
    assert_eq!(rows[0]["createdBy"], "Mia Member");
    assert!(rows[0]["groupKey"].is_null(), "no group key when not grouped");
    assert_eq!(props["purchaseOrders"]["total"], 2);
    assert_eq!(props["canCreate"], true);
    assert_eq!(props["states"].as_array().map(Vec::len), Some(6));
    assert_eq!(
        props["states"][1],
        json!({ "value": "to_approve", "label": "To approve" })
    );

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_cannot_reach_betas_list_or_export(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    order(&t.s.beta, &t.beta_only, &t.s.beta_user, &t.bolt, "1", "99").await?;

    for url in ["/beta/purchase-orders", "/beta/purchase-orders/export"] {
        let status = app
            .get(url)
            .acting_as(&t.s.alpha_user)
            .header("accept", "application/json")
            .await
            .status()
            .as_u16();
        assert!(status == 403 || status == 404, "{url} gave {status}");
    }

    Ok(())
}

#[laravel::test]
async fn alphas_list_and_export_never_show_betas_pos(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let alphas = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1", "10").await?;
    // Beta's first PO has Alpha's number too: tell them apart by supplier.
    let betas = order(&t.s.beta, &t.beta_only, &t.s.beta_user, &t.bolt, "1", "99").await?;
    assert_eq!(alphas.number, betas.number);
    // Beta's supplier filter or product filter never brings Beta's POs into Alpha's list.
    for url in [
        "/alpha/purchase-orders".to_owned(),
        format!("/alpha/purchase-orders?supplier={}", t.beta_only.id),
        format!("/alpha/purchase-orders?product={}", t.bolt.id),
        "/alpha/purchase-orders?search=beta".to_owned(),
    ] {
        let props = page(&app, &t.s.alpha_user, &url).await;
        let suppliers = column(&props["purchaseOrders"]["data"], "supplier");
        assert!(
            !suppliers.contains(&"Beta Only Supply".to_owned()),
            "{url}: {suppliers:?}"
        );
    }
    // The Supplier filter offers only the suppliers of this company's POs.
    let props = page(&app, &t.s.alpha_user, "/alpha/purchase-orders").await;
    assert_eq!(
        props["suppliers"],
        json!([{ "value": t.acme.id.to_string(), "label": "Acme Supply" }])
    );

    let rows = export_rows(&t.s.alpha, json!({})).await?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1][1], Data::String("Acme Supply".into()));
    assert!(!format!("{rows:?}").contains("Beta Only Supply"));
    let rows = export_rows(&t.s.alpha, json!({ "supplier": t.beta_only.id })).await?;
    assert_eq!(rows.len(), 1, "only the header");

    Ok(())
}

#[laravel::test]
async fn the_list_and_export_need_purchase_orders_view(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    // Sales managers may export, but see no purchase orders.
    let sales = member_in(&t.s.alpha, "Sal Sales", "sal@sales.test", &["sales_manager"]).await?;
    app.get("/alpha/purchase-orders")
        .acting_as(&sales)
        .await
        .assert_forbidden();
    app.get("/alpha/purchase-orders/export")
        .acting_as(&sales)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    // Purchase users see the list but may not export it, nor create without the permission.
    let buyer = member_in(&t.s.alpha, "Pat Buyer", "pat@buyer.test", &["purchase_user"]).await?;
    page(&app, &buyer, "/alpha/purchase-orders").await;
    app.get("/alpha/purchase-orders/export")
        .acting_as(&buyer)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    // Viewers see the list without "New purchase order".
    let viewer = member_in(&t.s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    assert_eq!(page(&app, &viewer, "/alpha/purchase-orders").await["canCreate"], false);
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::event.eq("data.exported"))
            .count()
            .await?,
        0
    );

    Ok(())
}

// --- Search and filters --------------------------------------------------------------------

#[laravel::test]
async fn search_finds_the_number_and_the_supplier_name(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let first = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1", "1").await?;
    let second = order(&t.s.alpha, &t.bolt_works, &t.s.alpha_user, &t.bolt, "1", "1").await?;

    let number = &first.number;
    let tail = &number[number.len() - 3..];
    assert_eq!(
        listed(&app, &t.s.alpha_user, &format!("/alpha/purchase-orders?search={tail}")).await,
        [number.as_str()]
    );
    assert_eq!(
        listed(&app, &t.s.alpha_user, "/alpha/purchase-orders?search=bolt%20WORKS").await,
        [second.number.as_str()]
    );
    assert!(
        listed(&app, &t.s.alpha_user, "/alpha/purchase-orders?search=nothing")
            .await
            .is_empty()
    );

    Ok(())
}

#[laravel::test]
async fn filters_narrow_by_state_supplier_product_and_to_approve(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let draft = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1", "1").await?;
    let waiting = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.nut, "1", "1").await?;
    set_po_state(&waiting, PoState::ToApprove).await?;
    let approved = purchase_order(
        &t.s.alpha,
        &t.bolt_works,
        &t.s.alpha_user,
        vec![po_line(&t.nut, "1", "1"), po_line(&t.bolt, "2", "1")],
    )
    .await?;
    set_po_state(&approved, PoState::Approved).await?;
    let user = &t.s.alpha_user;

    assert_eq!(
        listed(&app, user, "/alpha/purchase-orders?state=approved").await,
        [approved.number.as_str()]
    );
    assert_eq!(
        listed(&app, user, "/alpha/purchase-orders?to_approve=1").await,
        [waiting.number.as_str()]
    );
    // Two filters together: To approve and another state match nothing.
    assert!(
        listed(&app, user, "/alpha/purchase-orders?to_approve=1&state=draft")
            .await
            .is_empty()
    );
    assert_eq!(
        listed(&app, user, &format!("/alpha/purchase-orders?supplier={}", t.acme.id)).await,
        [waiting.number.clone(), draft.number.clone()]
    );
    // Any line of the product.
    let props = page(&app, user, &format!("/alpha/purchase-orders?product={}", t.bolt.id)).await;
    assert_eq!(
        column(&props["purchaseOrders"]["data"], "number"),
        [approved.number.clone(), draft.number.clone()]
    );
    assert_eq!(
        props["productFilter"],
        json!({ "value": t.bolt.id.to_string(), "label": "[BOLT-M8] Hex bolt M8" })
    );
    assert_eq!(props["filters"]["product"], t.bolt.id);
    // An unknown state is dropped, not an error: everything shows.
    assert_eq!(listed(&app, user, "/alpha/purchase-orders?state=lost").await.len(), 3);

    Ok(())
}

#[laravel::test]
async fn sorting_by_total_and_expected_date(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let small = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1", "5").await?;
    let big = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1", "500").await?;
    let middle = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1", "50").await?;
    let user = &t.s.alpha_user;

    assert_eq!(
        listed(&app, user, "/alpha/purchase-orders?sort=-total").await,
        [big.number.clone(), middle.number.clone(), small.number.clone()]
    );
    assert_eq!(
        listed(&app, user, "/alpha/purchase-orders?sort=total").await,
        [small.number.clone(), middle.number.clone(), big.number.clone()]
    );
    assert_eq!(
        listed(&app, user, "/alpha/purchase-orders?sort=number").await,
        [small.number.clone(), big.number.clone(), middle.number.clone()]
    );

    let mut with_date = middle.clone();
    app::audit::transaction(async || {
        laravel::model::update!(with_date {
            expected_date: Some("2026-12-31".parse::<laravel::time::civil::Date>().expect("a date"))
        })
        .await?;
        Ok(())
    })
    .await?;
    // POs without an expected date come last either way.
    for sort in ["expected", "-expected"] {
        let numbers = listed(&app, user, &format!("/alpha/purchase-orders?sort={sort}")).await;
        assert_eq!(numbers[0], middle.number, "{sort}");
    }

    Ok(())
}

// --- Group by ------------------------------------------------------------------------------

#[laravel::test]
async fn group_by_state_counts_every_page(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    for n in 0..27 {
        let po = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1", "1").await?;
        if n % 9 == 0 {
            set_po_state(&po, PoState::Cancelled).await?;
        }
    }
    let user = &t.s.alpha_user;

    let first = page(&app, user, "/alpha/purchase-orders?group_by=state&per_page=25").await;
    assert_eq!(
        first["groups"],
        json!([{ "key": "draft", "label": "Draft", "count": 24 }, { "key": "cancelled", "label": "Cancelled", "count": 3 }])
    );
    let rows = first["purchaseOrders"]["data"].as_array().expect("rows").clone();
    assert_eq!(rows.len(), 25);
    assert_eq!(rows[0]["groupKey"], "draft");
    assert_eq!(rows[24]["groupKey"], "cancelled");

    let second = page(&app, user, "/alpha/purchase-orders?group_by=state&per_page=25&page=2").await;
    assert_eq!(
        second["groups"],
        json!([{ "key": "cancelled", "label": "Cancelled", "count": 3 }])
    );

    Ok(())
}

#[laravel::test]
async fn group_by_supplier_uses_names_and_this_companys_counts(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    order(&t.s.alpha, &t.bolt_works, &t.s.alpha_user, &t.bolt, "1", "1").await?;
    order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1", "1").await?;
    order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1", "1").await?;
    // Beta's PO from Acme never counts in Alpha.
    order(&t.s.beta, &t.acme, &t.s.beta_user, &t.bolt, "1", "1").await?;

    let props = page(&app, &t.s.alpha_user, "/alpha/purchase-orders?group_by=supplier").await;
    assert_eq!(
        props["groups"],
        json!([
            { "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 2 },
            { "key": t.bolt_works.id.to_string(), "label": "Bolt Works", "count": 1 },
        ])
    );
    assert_eq!(
        column(&props["purchaseOrders"]["data"], "supplier"),
        ["Acme Supply", "Acme Supply", "Bolt Works"]
    );

    Ok(())
}

// --- The export ----------------------------------------------------------------------------

#[laravel::test]
async fn the_export_holds_the_filtered_rows_across_pages_in_page_order(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    for n in 0..30 {
        let supplier = if n % 3 == 0 { &t.bolt_works } else { &t.acme };
        order(
            &t.s.alpha,
            supplier,
            &t.s.alpha_user,
            &t.bolt,
            "1",
            &format!("{}", n + 1),
        )
        .await?;
    }

    let mut on_pages = Vec::new();
    for n in 1..=2 {
        let url = format!("/alpha/purchase-orders?group_by=supplier&sort=-total&per_page=25&page={n}");
        on_pages.extend(listed(&app, &t.s.alpha_user, &url).await);
    }
    assert_eq!(on_pages.len(), 30);

    let rows = export_rows(&t.s.alpha, json!({ "group_by": "supplier", "sort": "-total" })).await?;
    assert_eq!(first_column(&rows), on_pages);
    let headers: Vec<String> = rows[0].iter().map(ToString::to_string).collect();
    assert_eq!(
        headers,
        [
            "Number",
            "Supplier",
            "Created (Asia/Manila)",
            "Expected date",
            "State",
            "Total (PHP)",
            "Created by",
        ]
    );
    assert_eq!(rows[1][4], Data::String("Draft".into()));
    assert_eq!(rows[1][6], Data::String("Mia Member".into()));

    let filtered = export_rows(&t.s.alpha, json!({ "supplier": t.bolt_works.id })).await?;
    assert_eq!(filtered.len(), 11);

    Ok(())
}

#[laravel::test]
async fn exporting_downloads_the_file_and_writes_data_exported(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1", "1").await?;
    order(&t.s.alpha, &t.bolt_works, &t.s.alpha_user, &t.bolt, "1", "1").await?;

    let url = format!(
        "/alpha/purchase-orders/export?search=po&state=draft&supplier={}&group_by=state&sort=-total&page=2",
        t.acme.id
    );
    app.get(&url)
        .acting_as(&t.s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_header("cache-control", "no-store")
        .assert_header_contains("content-type", "spreadsheetml")
        .assert_header_contains("content-disposition", "purchase-orders-alpha-");

    let entries = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .get()
        .await?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].company_id, Some(t.s.alpha.id));
    let changes: Vec<(String, Option<String>)> = entries[0]
        .changes
        .0
        .iter()
        .map(|change| (change.field.clone(), change.new.clone()))
        .collect();
    assert_eq!(
        changes,
        [
            ("List".to_owned(), Some("Purchase orders".to_owned())),
            (
                "Filters".to_owned(),
                Some(
                    "Search \"po\"; State Draft; Supplier Acme Supply; grouped by State; sorted by Total (high–low)"
                        .to_owned()
                )
            ),
            ("Rows".to_owned(), Some("1".to_owned())),
        ]
    );

    // Not from the Export button: a plain link from another site.
    app.get("/alpha/purchase-orders/export")
        .acting_as(&t.s.alpha_user)
        .header("sec-fetch-site", "cross-site")
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn describe_names_every_filter(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;

    assert_eq!(
        purchase_order_list::describe(&t.s.alpha, &query(json!({}))).await?,
        "No filters"
    );
    assert_eq!(
        purchase_order_list::describe(
            &t.s.alpha,
            &query(json!({
                "product": t.nut.id,
                "to_approve": "1",
                "state": "partially_received",
                "sort": "expected",
            }))
        )
        .await?,
        "State Partially received; Product [NUT-M8] Hex nut M8; To approve; sorted by Expected date (earliest first)"
    );
    assert_eq!(
        purchase_order_list::describe(
            &t.s.alpha,
            &query(json!({ "supplier": 999_999, "group_by": "supplier", "sort": "-created" }))
        )
        .await?,
        "Supplier #999999; grouped by Supplier; sorted by Created (newest first)"
    );
    let long = "x".repeat(150);
    assert_eq!(
        purchase_order_list::describe(&t.s.alpha, &query(json!({ "search": long }))).await?,
        format!("Search \"{}\"", "x".repeat(100))
    );

    Ok(())
}
