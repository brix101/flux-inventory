//! Sprint 15 slice 7, Purchase → Receipts: this company's receipts only, search, filters, Group
//! by, sorting, the export, the receipt page's arrows, and the receipt number in the Moves list.

use crate::support::{
    TwoCompanies, approved_po, assert_cannot_reach, location, main_warehouse, member_in, po_line, po_lines, product,
    put_in_groups, read_sheet, receive, receive_po, supplier, two_companies,
};
use app::audit;
use app::export;
use app::http::handlers::{receipt_exports, stock_move_exports};
use app::models::{
    AuditLog, Company, Group, GroupPermission, GroupUser, Location, Partner, Product, PurchaseOrder, Receipt, User,
};
use app::receipt_list::{self, ReceiptListQuery};
use app::receiving::{self, ReceiveInput};
use calamine::Data;
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

/// Alpha (in Manila) and Beta, a purchase manager in each (view, receive, export). Alpha buys from
/// Acme Supply (one PO received in two receipts: 6 bolts into WH/Stock, then 4 into WH/Shelf B)
/// and Bolt Works (5 nuts into WH/Stock); Beta from Beta Only Supply (one receipt). In Manila
/// time, R1 came on 2 Dec at 04:00, R2 on 2 Dec at 18:00 and R3 on 3 Dec at 01:00.
struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt_works: Partner,
    beta_only: Partner,
    bolt: Product,
    nut: Product,
    shelf_b: Location,
    acme_po: PurchaseOrder,
    works_po: PurchaseOrder,
    r1: Receipt,
    r2: Receipt,
    r3: Receipt,
    beta_receipt: Receipt,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    audit::act_as(&s.alpha_user);
    for (company, user) in [(&s.alpha, &s.alpha_user), (&s.beta, &s.beta_user)] {
        put_in_groups(company, user, &["purchase_manager"]).await?;
    }
    let mut alpha = s.alpha.clone();
    audit::transaction(async || {
        update!(alpha {
            timezone: "Asia/Manila"
        })
        .await?;
        Ok(())
    })
    .await?;
    let s = TwoCompanies { alpha, ..s };

    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt_works = supplier(&s.alpha, "Bolt Works").await?;
    let beta_only = supplier(&s.beta, "Beta Only Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let shelf_b = location(&s.alpha, &main_warehouse(&s.alpha).await?, "Shelf B").await?;

    let acme_po = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "12")]).await?;
    let works_po = approved_po(&s.alpha, &bolt_works, &s.alpha_user, vec![po_line(&nut, "5", "3")]).await?;
    let r1 = receive_po(&s.alpha, &acme_po, &["6"]).await?;
    let r2 = receiving::receive(
        &s.alpha,
        acme_po.id,
        ReceiveInput {
            location_id: shelf_b.id,
            supplier_reference: None,
            notes: None,
            lines: vec![(po_lines(&acme_po).await?[0].id, "4".parse().expect("a quantity"))],
        },
    )
    .await?;
    let r3 = receive_po(&s.alpha, &works_po, &["5"]).await?;
    let r1 = received_at(r1, "2026-12-01T20:00:00Z").await?;
    let r2 = received_at(r2, "2026-12-02T10:00:00Z").await?;
    let r3 = received_at(r3, "2026-12-02T17:00:00Z").await?;

    audit::act_as(&s.beta_user);
    let beta_po = approved_po(&s.beta, &beta_only, &s.beta_user, vec![po_line(&bolt, "2", "1")]).await?;
    let beta_receipt = receive_po(&s.beta, &beta_po, &["2"]).await?;
    audit::act_as(&s.alpha_user);

    Ok(Setup {
        s,
        acme,
        bolt_works,
        beta_only,
        bolt,
        nut,
        shelf_b,
        acme_po,
        works_po,
        r1,
        r2,
        r3,
        beta_receipt,
    })
}

/// Moves the receipt's time of Receive (receipts are never back-dated in the app; tests need days).
async fn received_at(mut receipt: Receipt, at: &str) -> laravel::Result<Receipt> {
    let at: Timestamp = at.parse().expect("a timestamp");
    update!(receipt { received_at: at }).await?;
    Ok(receipt)
}

async fn page(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let mut props = json!({});
    for key in [
        "receipts",
        "groups",
        "filters",
        "suppliers",
        "locations",
        "productFilter",
    ] {
        props[key] = page.prop(key).cloned().unwrap_or(Value::Null);
    }
    props
}

fn numbers(rows: &Value) -> Vec<String> {
    rows.as_array()
        .expect("a list")
        .iter()
        .map(|row| row["number"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The receipt numbers on the list page, in page order.
async fn listed(app: &Application, user: &User, url: &str) -> Vec<String> {
    numbers(&page(app, user, url).await["receipts"]["data"])
}

fn names(receipts: &[&Receipt]) -> Vec<String> {
    receipts.iter().map(|receipt| receipt.number.clone()).collect()
}

fn query(value: Value) -> ReceiptListQuery {
    serde_json::from_value(value).expect("list query")
}

/// The export's rows in `company`, header first.
async fn export_rows(company: &Company, value: Value) -> laravel::Result<Vec<Vec<Data>>> {
    let sheet = receipt_exports::sheet(company, &query(value)).await?;
    let bytes = export::workbook(&sheet, &export::timezone(company))?;
    Ok(read_sheet(&bytes))
}

fn first_column(rows: &[Vec<Data>]) -> Vec<String> {
    rows[1..].iter().map(|row| row[0].to_string()).collect()
}

/// A group in `company` with exactly these permissions, and `user` in it.
async fn custom_group(company_id: i64, permissions: &[&str], user: &User) -> laravel::Result<()> {
    let group = create!(Group {
        company_id: company_id,
        name: "Custom",
        level: 0,
    })
    .await?;
    for permission in permissions {
        create!(GroupPermission {
            group_id: group.id,
            permission: *permission,
        })
        .await?;
    }
    group
        .users()
        .attach((user, joined!(GroupUser { company_id: company_id })))
        .await
}

// --- The list ------------------------------------------------------------------------------

#[laravel::test]
async fn the_list_shows_this_companys_receipts_newest_first(app: Application) -> laravel::Result<()> {
    let t = setup().await?;

    let props = page(&app, &t.s.alpha_user, "/alpha/receipts").await;
    let rows = &props["receipts"]["data"];
    assert_eq!(numbers(rows), names(&[&t.r3, &t.r2, &t.r1]));
    assert_eq!(props["receipts"]["total"], 3);
    assert_eq!(
        rows[1],
        json!({
            "id": t.r2.id,
            "number": t.r2.number,
            "purchaseOrder": { "id": t.acme_po.id, "number": t.acme_po.number },
            "supplier": "Acme Supply",
            "receivedAt": rows[1]["receivedAt"],
            "location": "WH/Shelf B",
            "receivedBy": "Mia Member",
        })
    );
    assert_eq!(rows[0]["supplier"], "Bolt Works");
    assert_eq!(rows[0]["location"], "WH/Stock");
    assert!(rows[0].get("groupKey").is_none(), "no group key when not grouped");
    assert_eq!(
        props["suppliers"],
        json!([
            { "value": t.acme.id.to_string(), "label": "Acme Supply" },
            { "value": t.bolt_works.id.to_string(), "label": "Bolt Works" },
        ])
    );
    assert_eq!(
        props["productFilter"],
        Value::Null,
        "no product filter, and no product list"
    );
    let locations: Vec<&str> = props["locations"]
        .as_array()
        .expect("locations")
        .iter()
        .map(|option| option["label"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(locations, ["WH/Shelf B", "WH/Stock"]);

    Ok(())
}

#[laravel::test]
async fn sorting_by_number_and_received_at(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    assert_eq!(
        listed(&app, mia, "/alpha/receipts?sort=number").await,
        names(&[&t.r1, &t.r2, &t.r3])
    );
    assert_eq!(
        listed(&app, mia, "/alpha/receipts?sort=-number").await,
        names(&[&t.r3, &t.r2, &t.r1])
    );
    assert_eq!(
        listed(&app, mia, "/alpha/receipts?sort=received").await,
        names(&[&t.r1, &t.r2, &t.r3])
    );
    Ok(())
}

// --- Permissions and isolation -------------------------------------------------------------

#[laravel::test]
async fn the_list_and_export_need_purchase_orders_view(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    // Sales managers may export, but see no purchase orders.
    let sales = member_in(&t.s.alpha, "Sam Sales", "sam@sales.test", &["sales_manager"]).await?;
    app.get("/alpha/receipts").acting_as(&sales).await.assert_forbidden();
    app.get("/alpha/receipts/export")
        .acting_as(&sales)
        .header("accept", "application/json")
        .await
        .assert_forbidden();
    app.get(format!("/alpha/receipts/{}", t.r1.id))
        .acting_as(&sales)
        .await
        .assert_forbidden();

    // Inventory users see receipts but may not export them.
    let ivy = member_in(&t.s.alpha, "Ivy Inventory", "ivy@inventory.test", &["inventory_user"]).await?;
    app.get("/alpha/receipts").acting_as(&ivy).await.assert_ok();
    app.get("/alpha/receipts/export")
        .acting_as(&ivy)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    let exported = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .count()
        .await?;
    assert_eq!(exported, 0);
    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_cannot_reach_betas_receipts(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    for url in ["/beta/receipts", "/beta/receipts/export"] {
        let status = app
            .get(url)
            .acting_as(mia)
            .header("accept", "application/json")
            .await
            .status()
            .as_u16();
        assert_eq!(status, 403, "{url}");
    }
    assert_cannot_reach(&app, mia, &format!("/beta/receipts/{}", t.beta_receipt.id)).await;
    // Beta's receipt through Alpha's URL.
    app.get(format!("/alpha/receipts/{}", t.beta_receipt.id))
        .acting_as(mia)
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test]
async fn alphas_list_and_export_never_show_betas_receipts(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    let props = page(&app, mia, "/alpha/receipts").await;
    let suppliers = props["suppliers"].to_string();
    assert!(!suppliers.contains("Beta Only Supply"), "{suppliers}");
    // Beta's numbering starts again (RCPT2600001 is in both): check by id.
    let ids: Vec<i64> = props["receipts"]["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_i64().expect("an id"))
        .collect();
    assert!(!ids.contains(&t.beta_receipt.id));

    // Beta's supplier as a filter matches nothing here.
    let url = format!("/alpha/receipts?supplier={}", t.beta_only.id);
    assert!(listed(&app, mia, &url).await.is_empty());
    assert!(listed(&app, mia, "/alpha/receipts?search=Beta%20Only").await.is_empty());

    let rows = export_rows(&t.s.alpha, json!({})).await?;
    assert_eq!(first_column(&rows), names(&[&t.r3, &t.r2, &t.r1]));
    assert!(!rows.iter().flatten().any(|cell| cell == "Beta Only Supply"));
    let rows = export_rows(&t.s.alpha, json!({ "supplier": t.beta_only.id })).await?;
    assert_eq!(rows.len(), 1, "only the header");

    // And Beta sees only its own.
    assert_eq!(
        listed(&app, &t.s.beta_user, "/beta/receipts").await,
        std::slice::from_ref(&t.beta_receipt.number)
    );
    Ok(())
}

// --- Search and filters --------------------------------------------------------------------

#[laravel::test]
async fn search_finds_receipt_number_po_number_and_supplier(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    let url = format!("/alpha/receipts?search={}", t.r2.number);
    assert_eq!(listed(&app, mia, &url).await, names(&[&t.r2]));
    // Every receipt number starts RCPT.
    assert_eq!(
        listed(&app, mia, "/alpha/receipts?search=rcpt").await,
        names(&[&t.r3, &t.r2, &t.r1])
    );
    let url = format!("/alpha/receipts?search={}", t.works_po.number.to_lowercase());
    assert_eq!(listed(&app, mia, &url).await, names(&[&t.r3]));
    assert_eq!(
        listed(&app, mia, "/alpha/receipts?search=acme").await,
        names(&[&t.r2, &t.r1])
    );
    assert!(listed(&app, mia, "/alpha/receipts?search=nothing").await.is_empty());
    Ok(())
}

#[laravel::test]
async fn each_filter_narrows_the_list(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    let url = format!("/alpha/receipts?supplier={}", t.bolt_works.id);
    assert_eq!(listed(&app, mia, &url).await, names(&[&t.r3]));
    let url = format!("/alpha/receipts?location={}", t.shelf_b.id);
    assert_eq!(listed(&app, mia, &url).await, names(&[&t.r2]));
    let url = format!("/alpha/receipts?product={}", t.bolt.id);
    assert_eq!(listed(&app, mia, &url).await, names(&[&t.r2, &t.r1]));
    let url = format!("/alpha/receipts?product={}", t.nut.id);
    assert_eq!(listed(&app, mia, &url).await, names(&[&t.r3]));
    // Two filters together.
    let url = format!("/alpha/receipts?supplier={}&location={}", t.acme.id, t.shelf_b.id);
    assert_eq!(listed(&app, mia, &url).await, names(&[&t.r2]));

    let filters = &page(&app, mia, &url).await["filters"];
    assert_eq!(filters["supplier"], t.acme.id);
    assert_eq!(filters["location"], t.shelf_b.id);
    Ok(())
}

#[laravel::test]
async fn the_product_filter_names_any_product_and_lists_only_this_companys_receipts(
    app: Application,
) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let anchor = product(&t.s.alpha, "Wall anchor", "anchor-6").await?;
    let never_received = product(&t.s.alpha, "Washer M8", "WASH-M8").await?;
    let po = approved_po(&t.s.alpha, &t.acme, mia, vec![po_line(&anchor, "1", "1")]).await?;
    let anchor_receipt = receive_po(&t.s.alpha, &po, &["1"]).await?;
    // Beta receives a product of its own; Alpha never sees its receipt.
    audit::act_as(&t.s.beta_user);
    let beta_only = product(&t.s.beta, "Beta gasket", "GASKET-B").await?;
    let beta_po = approved_po(
        &t.s.beta,
        &t.beta_only,
        &t.s.beta_user,
        vec![po_line(&beta_only, "1", "1")],
    )
    .await?;
    receive_po(&t.s.beta, &beta_po, &["1"]).await?;
    audit::act_as(mia);

    // No list of products is sent: the toolbar searches the shared catalog instead.
    let response = app.get("/alpha/receipts").acting_as(mia).await;
    response.assert_ok().assert_inertia().missing("products");

    let url = format!("/alpha/receipts?product={}", anchor.id);
    assert_eq!(listed(&app, mia, &url).await, names(&[&anchor_receipt]));
    assert_eq!(
        page(&app, mia, &url).await["productFilter"],
        json!({ "value": anchor.id.to_string(), "label": "[anchor-6] Wall anchor" })
    );
    // A product never received here is still named; it lists nothing.
    let url = format!("/alpha/receipts?product={}", never_received.id);
    assert!(listed(&app, mia, &url).await.is_empty());
    assert_eq!(
        page(&app, mia, &url).await["productFilter"]["label"],
        "[WASH-M8] Washer M8"
    );
    // Beta's product: named (the catalog is shared), but Beta's receipt never shows.
    let url = format!("/alpha/receipts?product={}", beta_only.id);
    let props = page(&app, mia, &url).await;
    assert_eq!(props["receipts"]["data"], json!([]));
    assert_eq!(props["productFilter"]["label"], "[GASKET-B] Beta gasket");
    Ok(())
}

#[laravel::test]
async fn dates_are_days_in_the_companys_timezone(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    // R1 came at 20:00 UTC on 1 Dec: 2 Dec in Manila.
    assert_eq!(
        listed(&app, mia, "/alpha/receipts?from=2026-12-02&to=2026-12-02").await,
        names(&[&t.r2, &t.r1])
    );
    assert_eq!(
        listed(&app, mia, "/alpha/receipts?from=2026-12-03").await,
        names(&[&t.r3])
    );
    assert!(listed(&app, mia, "/alpha/receipts?to=2026-12-01").await.is_empty());
    assert_eq!(
        listed(&app, mia, "/alpha/receipts?to=2026-12-02").await,
        names(&[&t.r2, &t.r1])
    );
    // A date that isn't one is dropped by the query struct: no limit.
    assert_eq!(listed(&app, mia, "/alpha/receipts?from=soon").await.len(), 3);
    Ok(())
}

// --- Group by ------------------------------------------------------------------------------

#[laravel::test]
async fn group_by_supplier_with_counts(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    let props = page(&app, mia, "/alpha/receipts?group_by=supplier").await;
    assert_eq!(numbers(&props["receipts"]["data"]), names(&[&t.r2, &t.r1, &t.r3]));
    assert_eq!(props["receipts"]["data"][0]["groupKey"], t.acme.id.to_string());
    assert_eq!(
        props["groups"],
        json!([
            { "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 2 },
            { "key": t.bolt_works.id.to_string(), "label": "Bolt Works", "count": 1 },
        ])
    );

    // Counts across every page, on the same filters.
    let props = page(&app, mia, "/alpha/receipts?group_by=supplier&per_page=25&search=rcpt").await;
    assert_eq!(props["groups"][0]["count"], 2);
    let url = format!("/alpha/receipts?group_by=supplier&location={}", t.shelf_b.id);
    let props = page(&app, mia, &url).await;
    assert_eq!(
        props["groups"],
        json!([{ "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 1 }])
    );
    Ok(())
}

#[laravel::test]
async fn group_by_location_with_counts(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let stock = Location::main_of(t.s.alpha.id).await?;

    let props = page(&app, mia, "/alpha/receipts?group_by=location").await;
    assert_eq!(numbers(&props["receipts"]["data"]), names(&[&t.r2, &t.r3, &t.r1]));
    assert_eq!(
        props["groups"],
        json!([
            { "key": t.shelf_b.id.to_string(), "label": "WH/Shelf B", "count": 1 },
            { "key": stock.id.to_string(), "label": "WH/Stock", "count": 2 },
        ])
    );
    Ok(())
}

#[laravel::test]
async fn group_counts_on_the_second_page_count_every_page(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    // 26 more Bolt Works receipts: 2 Acme + 27 Bolt Works, on two pages of 25.
    for _ in 0..26 {
        let order = approved_po(
            &t.s.alpha,
            &t.bolt_works,
            &t.s.alpha_user,
            vec![po_line(&t.nut, "1", "1")],
        )
        .await?;
        receive_po(&t.s.alpha, &order, &["1"]).await?;
    }
    let mia = &t.s.alpha_user;

    let first = page(&app, mia, "/alpha/receipts?group_by=supplier&per_page=25").await;
    assert_eq!(
        first["groups"],
        json!([
            { "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 2 },
            { "key": t.bolt_works.id.to_string(), "label": "Bolt Works", "count": 27 },
        ])
    );
    let next = first["receipts"]["next_page_url"].as_str().expect("a next page");
    assert!(next.starts_with("/alpha/receipts?"), "a relative link: {next}");
    assert!(next.contains("group_by=supplier"), "keeps the Group by: {next}");

    let second = page(&app, mia, "/alpha/receipts?group_by=supplier&per_page=25&page=2").await;
    assert_eq!(second["receipts"]["data"].as_array().map(Vec::len), Some(4));
    assert_eq!(
        second["groups"],
        json!([{ "key": t.bolt_works.id.to_string(), "label": "Bolt Works", "count": 27 }])
    );
    Ok(())
}

#[laravel::test]
async fn unknown_sort_group_by_and_page_size_fall_back_to_the_defaults(app: Application) -> laravel::Result<()> {
    let t = setup().await?;

    let props = page(
        &app,
        &t.s.alpha_user,
        "/alpha/receipts?sort=bogus&group_by=bogus&per_page=7",
    )
    .await;
    assert_eq!(
        numbers(&props["receipts"]["data"]),
        names(&[&t.r3, &t.r2, &t.r1]),
        "newest first"
    );
    assert_eq!(props["groups"], json!([]), "not grouped");
    assert!(props["receipts"]["data"][0].get("groupKey").is_none());
    assert_eq!(props["receipts"]["per_page"], 50, "the default page size");
    assert_eq!(props["filters"]["sort"], Value::Null);
    assert_eq!(props["filters"]["group_by"], Value::Null);
    assert_eq!(props["filters"]["per_page"], Value::Null);
    Ok(())
}

// --- The export ----------------------------------------------------------------------------

#[laravel::test]
async fn the_export_holds_the_filtered_rows_across_pages(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    // 26 more Bolt Works receipts: two pages of 25.
    for _ in 0..26 {
        let order = approved_po(
            &t.s.alpha,
            &t.bolt_works,
            &t.s.alpha_user,
            vec![po_line(&t.nut, "1", "1")],
        )
        .await?;
        receive_po(&t.s.alpha, &order, &["1"]).await?;
    }
    let mia = &t.s.alpha_user;
    let url = format!("/alpha/receipts?supplier={}&per_page=25", t.bolt_works.id);
    assert_eq!(
        page(&app, mia, &url).await["receipts"]["data"].as_array().map(Vec::len),
        Some(25)
    );

    let rows = export_rows(
        &t.s.alpha,
        json!({ "supplier": t.bolt_works.id, "per_page": 25, "sort": "number" }),
    )
    .await?;
    assert_eq!(rows.len(), 1 + 27, "the header and every Bolt Works receipt");
    let listed = first_column(&rows);
    let mut sorted = listed.clone();
    sorted.sort();
    assert_eq!(listed, sorted, "in the list's order");
    assert_eq!(listed[0], t.r3.number);
    assert_eq!(
        rows[0].iter().map(ToString::to_string).collect::<Vec<_>>(),
        [
            "Number",
            "Purchase order",
            "Supplier",
            "Received at (Asia/Manila)",
            "Location",
            "Received by"
        ]
    );
    assert_eq!(rows[1][1].to_string(), t.works_po.number);
    assert_eq!(rows[1][2].to_string(), "Bolt Works");
    assert_eq!(rows[1][4].to_string(), "WH/Stock");
    assert_eq!(rows[1][5].to_string(), "Mia Member");
    Ok(())
}

#[laravel::test]
async fn exporting_downloads_the_file_and_writes_data_exported(app: Application) -> laravel::Result<()> {
    let t = setup().await?;

    let url = format!(
        "/alpha/receipts/export?search=rcpt&supplier={}&location={}&product={}&from=2026-12-01&to=2026-12-31&group_by=supplier&sort=number&page=2",
        t.acme.id, t.shelf_b.id, t.bolt.id
    );
    app.get(&url)
        .acting_as(&t.s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_header("cache-control", "no-store")
        .assert_header_contains("content-type", "spreadsheetml")
        .assert_header_contains("content-disposition", "receipts-alpha-");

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
            ("List".to_owned(), Some("Receipts".to_owned())),
            (
                "Filters".to_owned(),
                Some(
                    "Search \"rcpt\"; Supplier Acme Supply; Location WH/Shelf B; Product [BOLT-M8] Hex bolt M8; \
                     From 2026-12-01; To 2026-12-31; grouped by Supplier; sorted by Number (A–Z)"
                        .to_owned()
                )
            ),
            ("Rows".to_owned(), Some("1".to_owned())),
        ]
    );

    // Not from the Export button: a plain link from another site.
    app.get("/alpha/receipts/export")
        .acting_as(&t.s.alpha_user)
        .header("sec-fetch-site", "cross-site")
        .await
        .assert_forbidden();
    Ok(())
}

#[laravel::test]
async fn describe_names_no_filters_and_keeps_other_companies_names_out(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;

    assert_eq!(
        receipt_list::describe(&t.s.alpha, &query(json!({}))).await?,
        "No filters"
    );
    assert_eq!(
        receipt_list::describe(
            &t.s.alpha,
            &query(json!({ "supplier": t.beta_only.id, "sort": "-received", "group_by": "location" }))
        )
        .await?,
        format!(
            "Supplier #{}; grouped by Location; sorted by Received at (newest first)",
            t.beta_only.id
        )
    );
    Ok(())
}

// --- Arrows on the receipt page ------------------------------------------------------------

async fn neighbours(app: &Application, user: &User, url: &str) -> Value {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    let page = page.load_deferred_props().await;
    page.prop("neighbours").cloned().expect("a neighbours prop")
}

#[laravel::test]
async fn the_receipt_pages_arrows_follow_the_lists_filters(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    // The default list: newest first.
    assert_eq!(
        neighbours(&app, mia, &format!("/alpha/receipts/{}", t.r2.id)).await,
        json!({ "position": 2, "total": 3, "previousId": t.r3.id, "nextId": t.r1.id, "page": 1 })
    );
    // Acme's receipts by number.
    let query = format!("?supplier={}&sort=number", t.acme.id);
    assert_eq!(
        neighbours(&app, mia, &format!("/alpha/receipts/{}{query}", t.r1.id)).await,
        json!({ "position": 1, "total": 2, "previousId": null, "nextId": t.r2.id, "page": 1 })
    );
    assert_eq!(
        neighbours(&app, mia, &format!("/alpha/receipts/{}{query}", t.r2.id)).await,
        json!({ "position": 2, "total": 2, "previousId": t.r1.id, "nextId": null, "page": 1 })
    );
    // Not in the filtered list: no arrows.
    assert_eq!(
        neighbours(&app, mia, &format!("/alpha/receipts/{}{query}", t.r3.id)).await,
        Value::Null
    );
    Ok(())
}

// --- The Moves list's Document column -------------------------------------------------------

#[laravel::test]
async fn moves_show_the_receipt_and_link_it_only_with_purchase_orders_view(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let url = format!("/alpha/stock/moves?location={}", t.shelf_b.id);

    // Inventory users hold purchase-orders:view: the number links to the receipt.
    let ivy = member_in(&t.s.alpha, "Ivy Inventory", "ivy@inventory.test", &["inventory_user"]).await?;
    let response = app.get(&url).acting_as(&ivy).await;
    let page = response.assert_ok().assert_inertia();
    let row = page.prop("moves.data.0").cloned().expect("a move");
    assert_eq!(row["document"], t.r2.number);
    assert_eq!(row["documentUrl"], format!("/alpha/receipts/{}", t.r2.id));

    // Without it: the number as plain text, no link.
    let viewer = member_in(&t.s.alpha, "Vic Viewer", "vic@viewer.test", &[]).await?;
    custom_group(t.s.alpha.id, &["stock-movements:view", "data:export"], &viewer).await?;
    let response = app.get(&url).acting_as(&viewer).await;
    let page = response.assert_ok().assert_inertia();
    let row = page.prop("moves.data.0").cloned().expect("a move");
    assert_eq!(row["document"], t.r2.number);
    assert!(row.get("documentUrl").is_none(), "{row}");

    // A manual receipt (no PO) has no document.
    receive(&t.s.alpha, &t.nut, &t.shelf_b, "1", "2").await?;
    let response = app.get(&url).acting_as(&ivy).await;
    let page = response.assert_ok().assert_inertia();
    let row = page.prop("moves.data.0").cloned().expect("the manual move");
    assert_eq!(row["document"], Value::Null);
    assert!(row.get("documentUrl").is_none(), "{row}");
    assert_eq!(page.prop("moves.data.1.document").cloned(), Some(json!(t.r2.number)));

    // The export holds the number in its Document column.
    let filters = serde_json::from_value(json!({ "location": t.shelf_b.id })).expect("move filters");
    let sheet = stock_move_exports::sheet(&viewer, &t.s.alpha, &filters).await?;
    let bytes = export::workbook(&sheet, &export::timezone(&t.s.alpha))?;
    let rows = read_sheet(&bytes);
    let document = rows[0]
        .iter()
        .position(|cell| cell == "Document")
        .expect("a Document column");
    assert_eq!(rows[1][document].to_string(), "");
    assert_eq!(rows[2][document].to_string(), t.r2.number);
    Ok(())
}
