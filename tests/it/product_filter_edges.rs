//! Sprint 16 slice 5, the shared product filter, trying to break it: tampered `product` values,
//! hidden-here products on every list, another company's Hide here, the search's permission and
//! `archived` values, Group by counts across pages, the 10,000-row export cap with a filter, and
//! a product only Beta uses exported from Alpha.

use crate::support::{
    TwoCompanies, approved_po, assert_cannot_reach, main_location, member_in, override_access, po_line, product,
    purchase_order, put_in_groups, receive_po, supplier, two_companies,
};
use app::access::Permission;
use app::audit;
use app::export::MAX_ROWS;
use app::http::handlers::{purchase_order_exports, receipt_exports, stock_move_exports};
use app::models::{AuditLog, Company, CompanyProduct, Partner, Product, PurchaseOrder, Receipt, User};
use laravel::db;
use laravel::model::update;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Alpha buys the bolt (PO1, received as R1) and the nut (PO2, received as R2) from Acme Supply;
/// Beta buys its own Beta widget (WPO, received as WR) from Beta Only Supply.
struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
    nut: Product,
    widget: Product,
    po1: PurchaseOrder,
    po2: PurchaseOrder,
    r1: Receipt,
    r2: Receipt,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    for (company, user) in [(&s.alpha, &s.alpha_user), (&s.beta, &s.beta_user)] {
        put_in_groups(company, user, &["purchase_manager", "inventory_manager"]).await?;
    }
    audit::act_as(&s.alpha_user);
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let po1 = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "3", "1")]).await?;
    let r1 = receive_po(&s.alpha, &po1, &["3"]).await?;
    let po2 = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&nut, "2", "1")]).await?;
    let r2 = receive_po(&s.alpha, &po2, &["2"]).await?;

    audit::act_as(&s.beta_user);
    let beta_supply = supplier(&s.beta, "Beta Only Supply").await?;
    let widget = product(&s.beta, "Beta widget", "BW-1").await?;
    let wpo = approved_po(&s.beta, &beta_supply, &s.beta_user, vec![po_line(&widget, "5", "1")]).await?;
    receive_po(&s.beta, &wpo, &["5"]).await?;
    audit::act_as(&s.alpha_user);

    Ok(Setup {
        s,
        acme,
        bolt,
        nut,
        widget,
        po1,
        po2,
        r1,
        r2,
    })
}

/// The three lists: page URL, rows prop, export URL.
const LISTS: [(&str, &str, &str); 3] = [
    ("/alpha/stock/moves", "moves", "/alpha/stock/moves/export"),
    (
        "/alpha/purchase-orders",
        "purchaseOrders",
        "/alpha/purchase-orders/export",
    ),
    ("/alpha/receipts", "receipts", "/alpha/receipts/export"),
];

async fn props(app: &Application, user: &User, url: &str, keys: &[&str]) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let mut props = json!({});
    for key in keys {
        props[*key] = page.prop(key).cloned().unwrap_or(Value::Null);
    }
    props
}

fn ids(rows: &Value) -> Vec<Value> {
    rows.as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].clone())
        .collect()
}

async fn search(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).header("accept", "application/json").await;
    response.assert_ok();
    response.json()
}

/// Exports `url` as the Export button does and returns the Filters text of its history entry.
async fn exported_filters(app: &Application, user: &User, company: &Company, url: &str) -> laravel::Result<String> {
    app.get(url)
        .acting_as(user)
        .header("accept", "application/json")
        .await
        .assert_ok();
    let entry = AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id) & AuditLog::event.eq("data.exported"))
        .order_by(AuditLog::id.desc())
        .first()
        .await?
        .expect("an export entry");
    Ok(entry
        .changes
        .0
        .iter()
        .find(|change| change.field == "Filters")
        .and_then(|change| change.new.clone())
        .unwrap_or_default())
}

async fn export_entries(company: &Company) -> laravel::Result<usize> {
    Ok(AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id) & AuditLog::event.eq("data.exported"))
        .get()
        .await?
        .len())
}

async fn hide_here(company: &Company, product: &Product) -> laravel::Result<()> {
    let mut row = CompanyProduct::query()
        .filter(CompanyProduct::company_id.eq(company.id) & CompanyProduct::product_id.eq(product.id))
        .first()
        .await?
        .expect("this company's row");
    audit::transaction(async || {
        update!(row { active: false }).await?;
        Ok(())
    })
    .await?;
    Ok(())
}

fn query<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("filters")
}

// --- Tampered values -------------------------------------------------------------------------

#[laravel::test]
async fn a_product_value_that_is_not_an_id_is_ignored_and_shows_every_row(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    for (url, rows, export) in LISTS {
        let all = props(&app, mia, url, &[rows]).await;
        let all = ids(&all[rows]["data"]);
        assert_eq!(all.len(), 2, "{url}: two of Alpha's rows");
        for value in ["abc", "1.5", "99999999999999999999999", "%27%20or%201%3D1", "1e3", ""] {
            let page = props(&app, mia, &format!("{url}?product={value}"), &[rows, "productFilter"]).await;
            assert_eq!(ids(&page[rows]["data"]), all, "{url}?product={value}");
            assert_eq!(page["productFilter"], Value::Null, "{url}?product={value}");
        }
        let filters = exported_filters(&app, mia, &t.s.alpha, &format!("{export}?product=abc")).await?;
        assert!(!filters.contains("Product"), "{export}: {filters}");
    }
    Ok(())
}

#[laravel::test]
async fn a_zero_or_negative_product_id_lists_nothing_and_is_named_by_id(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    for (url, rows, export) in LISTS {
        for value in ["0", "-5", "9223372036854775807"] {
            let page = props(&app, mia, &format!("{url}?product={value}"), &[rows, "productFilter"]).await;
            assert_eq!(page[rows]["data"], json!([]), "{url}?product={value}");
            assert_eq!(
                page["productFilter"],
                json!({ "value": value, "label": format!("#{value}") }),
                "{url}?product={value}"
            );
        }
        let filters = exported_filters(&app, mia, &t.s.alpha, &format!("{export}?product=-5")).await?;
        assert!(filters.starts_with("Product #-5"), "{export}: {filters}");
    }
    Ok(())
}

// --- Hidden here -------------------------------------------------------------------------------

#[laravel::test]
async fn a_product_hidden_here_still_filters_every_list_and_export(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    hide_here(&t.s.alpha, &t.bolt).await?;
    let chip = json!({ "value": t.bolt.id.to_string(), "label": "[BOLT-M8] Hex bolt M8" });

    let moves = props(
        &app,
        mia,
        &format!("/alpha/stock/moves?product={}", t.bolt.id),
        &["moves", "productFilter"],
    )
    .await;
    assert_eq!(moves["moves"]["data"].as_array().map(Vec::len), Some(1));
    assert_eq!(moves["moves"]["data"][0]["productId"], json!(t.bolt.id));
    assert_eq!(moves["productFilter"], chip);
    let orders = props(
        &app,
        mia,
        &format!("/alpha/purchase-orders?product={}", t.bolt.id),
        &["purchaseOrders", "productFilter"],
    )
    .await;
    assert_eq!(ids(&orders["purchaseOrders"]["data"]), [json!(t.po1.id)]);
    assert_eq!(orders["productFilter"], chip);
    let receipts = props(
        &app,
        mia,
        &format!("/alpha/receipts?product={}", t.bolt.id),
        &["receipts", "productFilter"],
    )
    .await;
    assert_eq!(ids(&receipts["receipts"]["data"]), [json!(t.r1.id)]);
    assert_eq!(receipts["productFilter"], chip);

    let filters = json!({ "product": t.bolt.id });
    assert_eq!(
        stock_move_exports::sheet(mia, &t.s.alpha, &query(filters.clone()))
            .await?
            .rows
            .len(),
        1
    );
    assert_eq!(
        purchase_order_exports::sheet(&t.s.alpha, &query(filters.clone()), None)
            .await?
            .rows
            .len(),
        1
    );
    assert_eq!(receipt_exports::sheet(&t.s.alpha, &query(filters)).await?.rows.len(), 1);
    Ok(())
}

#[laravel::test]
async fn another_companys_hide_here_is_not_marked_in_this_companys_search(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    // Beta uses the nut too, then hides it there.
    audit::act_as(&t.s.beta_user);
    let stock = main_location(&t.s.beta).await?;
    crate::support::receive(&t.s.beta, &t.nut, &stock, "1", "1").await?;
    hide_here(&t.s.beta, &t.nut).await?;
    audit::act_as(&t.s.alpha_user);

    assert_eq!(
        search(&app, &t.s.alpha_user, "/alpha/products/search?q=nut&archived=1").await,
        json!([{ "value": t.nut.id, "label": "Hex nut M8", "description": "NUT-M8" }]),
        "Alpha still uses the nut"
    );
    assert_eq!(
        search(&app, &t.s.alpha_user, "/alpha/products/search?q=nut").await,
        json!([{ "value": t.nut.id, "label": "Hex nut M8", "description": "NUT-M8" }]),
    );
    assert_eq!(
        search(&app, &t.s.beta_user, "/beta/products/search?q=nut&archived=1").await,
        json!([{ "value": t.nut.id, "label": "Hex nut M8", "description": "NUT-M8 · Hidden here" }]),
    );
    assert_eq!(
        search(&app, &t.s.beta_user, "/beta/products/search?q=nut").await,
        json!([]),
        "⌘K in Beta leaves it out"
    );
    Ok(())
}

// --- The search: permission and `archived` values ----------------------------------------------

#[laravel::test]
async fn only_archived_1_widens_the_search(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mut nut = t.nut.clone();
    audit::transaction(async || {
        update!(nut { active: false }).await?;
        Ok(())
    })
    .await?;

    for value in ["0", "true", "yes", "11", ""] {
        assert_eq!(
            search(
                &app,
                &t.s.alpha_user,
                &format!("/alpha/products/search?q=nut&archived={value}")
            )
            .await,
            json!([]),
            "archived={value}"
        );
    }
    assert_eq!(
        search(&app, &t.s.alpha_user, "/alpha/products/search?q=nut&archived=1").await,
        json!([{ "value": nut.id, "label": "Hex nut M8", "description": "NUT-M8 · Archived" }]),
    );
    // A product with no SKU reads as its state alone.
    let mut loose = product(&t.s.alpha, "Loose washer", "").await?;
    audit::transaction(async || {
        update!(loose { active: false }).await?;
        Ok(())
    })
    .await?;
    assert_eq!(
        search(&app, &t.s.alpha_user, "/alpha/products/search?q=loose&archived=1").await,
        json!([{ "value": loose.id, "label": "Loose washer", "description": "Archived" }]),
    );
    Ok(())
}

#[laravel::test]
async fn the_archived_search_needs_products_view_here_but_a_linked_chip_is_still_named(
    app: Application,
) -> laravel::Result<()> {
    let t = setup().await?;
    // Sees stock moves, may not view products.
    let stan = member_in(&t.s.alpha, "Stan Stock", "stan@example.com", &["inventory_manager"]).await?;
    override_access(&t.s.alpha, &stan, &[(Permission::ProductsView, false)]).await?;

    for url in [
        "/alpha/products/search?q=bolt&archived=1",
        "/alpha/products/search?archived=1",
    ] {
        app.get(url)
            .acting_as(&stan)
            .header("accept", "application/json")
            .await
            .assert_forbidden();
    }
    // Beta's member may view products in Beta, not in Alpha: Alpha's search is not theirs.
    assert_cannot_reach(&app, &t.s.beta_user, "/alpha/products/search?q=bolt&archived=1").await;

    // A link from elsewhere still names its product on the Moves chip, and filters.
    let page = props(
        &app,
        &stan,
        &format!("/alpha/stock/moves?product={}", t.bolt.id),
        &["moves", "productFilter"],
    )
    .await;
    assert_eq!(
        page["productFilter"],
        json!({ "value": t.bolt.id.to_string(), "label": "[BOLT-M8] Hex bolt M8" })
    );
    assert_eq!(page["moves"]["data"].as_array().map(Vec::len), Some(1));
    Ok(())
}

// --- Isolation in the exports ------------------------------------------------------------------

#[laravel::test]
async fn alphas_exports_of_a_product_only_beta_uses_are_empty_but_name_it(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let filters = json!({ "product": t.widget.id });

    assert!(
        stock_move_exports::sheet(mia, &t.s.alpha, &query(filters.clone()))
            .await?
            .rows
            .is_empty()
    );
    assert!(
        purchase_order_exports::sheet(&t.s.alpha, &query(filters.clone()), None)
            .await?
            .rows
            .is_empty()
    );
    assert!(
        receipt_exports::sheet(&t.s.alpha, &query(filters))
            .await?
            .rows
            .is_empty()
    );
    for (_, _, export) in LISTS {
        let text = exported_filters(&app, mia, &t.s.alpha, &format!("{export}?product={}", t.widget.id)).await?;
        assert_eq!(text, "Product [BW-1] Beta widget", "{export}");
        assert!(!text.contains("Beta Only Supply"));
    }
    // And Beta's export of the same product has Beta's rows only.
    let beta = json!({ "product": t.widget.id });
    assert_eq!(receipt_exports::sheet(&t.s.beta, &query(beta)).await?.rows.len(), 1);
    let alpha_bolt = json!({ "product": t.bolt.id });
    assert!(
        receipt_exports::sheet(&t.s.beta, &query(alpha_bolt))
            .await?
            .rows
            .is_empty(),
        "Alpha's bolt receipt stays out of Beta's export"
    );
    Ok(())
}

// --- The 10,000-row cap --------------------------------------------------------------------------

#[laravel::test]
async fn the_export_cap_counts_only_the_filtered_rows(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let stock = main_location(&t.s.alpha).await?;
    let (company_id, bolt_id, to_id) = (t.s.alpha.id, t.bolt.id, stock.id);
    // 10,000 more moves of the bolt, written directly (the engine would take minutes).
    let count = MAX_ROWS as i64;
    db::query!(
        "insert into stock_moves (company_id, product_id, kind, to_location_id, quantity, unit_cost, \
         average_cost_after, quantity_after, created_at) \
         select {company_id}, {bolt_id}, 'receipt', {to_id}, 1, 1, 1, 1, now() from generate_series(1, {count})"
    )
    .statement()
    .await?;
    let before = export_entries(&t.s.alpha).await?;

    // The bolt has 10,001 moves: refused, nothing logged.
    app.get(format!("/alpha/stock/moves/export?product={bolt_id}"))
        .acting_as(mia)
        .header("accept", "application/json")
        .await
        .assert_invalid(&["export"]);
    assert_eq!(export_entries(&t.s.alpha).await?, before);

    // The nut's single move exports, though the company has 10,002.
    let text = exported_filters(
        &app,
        mia,
        &t.s.alpha,
        &format!("/alpha/stock/moves/export?product={}", t.nut.id),
    )
    .await?;
    assert_eq!(text, "Product [NUT-M8] Hex nut M8");
    let sheet = stock_move_exports::sheet(mia, &t.s.alpha, &query(json!({ "product": t.nut.id }))).await?;
    assert_eq!(sheet.rows.len(), 1);
    Ok(())
}

// --- Group by across pages -----------------------------------------------------------------------

#[laravel::test]
async fn group_counts_with_a_product_filter_cover_every_page(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    // 26 drafts with the bolt (newest first, so they run onto page 2), and one with the nut only.
    for _ in 0..26 {
        purchase_order(&t.s.alpha, &t.acme, mia, vec![po_line(&t.bolt, "1", "1")]).await?;
    }
    purchase_order(&t.s.alpha, &t.acme, mia, vec![po_line(&t.nut, "1", "1")]).await?;

    let keys = ["purchaseOrders", "groups"];
    let first = props(
        &app,
        mia,
        &format!(
            "/alpha/purchase-orders?product={}&group_by=state&per_page=25",
            t.bolt.id
        ),
        &keys,
    )
    .await;
    assert_eq!(first["purchaseOrders"]["data"].as_array().map(Vec::len), Some(25));
    let counts = |groups: &Value| -> Vec<(String, i64)> {
        groups
            .as_array()
            .expect("groups")
            .iter()
            .map(|group| {
                (
                    group["label"].as_str().unwrap_or_default().to_owned(),
                    group["count"].as_i64().unwrap_or_default(),
                )
            })
            .collect()
    };
    // Page 1 shows 25 drafts; the header counts all 26.
    assert_eq!(counts(&first["groups"]), [("Draft".to_owned(), 26)]);
    let second = props(
        &app,
        mia,
        &format!(
            "/alpha/purchase-orders?product={}&group_by=state&per_page=25&page=2",
            t.bolt.id
        ),
        &keys,
    )
    .await;
    assert_eq!(second["purchaseOrders"]["data"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        counts(&second["groups"]),
        [("Draft".to_owned(), 26), ("Received".to_owned(), 1)],
        "the nut's draft and PO2 are never counted"
    );
    assert!(
        !ids(&first["purchaseOrders"]["data"])
            .iter()
            .chain(ids(&second["purchaseOrders"]["data"]).iter())
            .any(|id| *id == json!(t.po2.id))
    );

    // Receipts: 25 more partial receipts of one bolt PO.
    let big = approved_po(&t.s.alpha, &t.acme, mia, vec![po_line(&t.bolt, "30", "1")]).await?;
    for _ in 0..25 {
        receive_po(&t.s.alpha, &big, &["1"]).await?;
    }
    let keys = ["receipts", "groups"];
    for page in [1, 2] {
        let props = props(
            &app,
            mia,
            &format!(
                "/alpha/receipts?product={}&group_by=supplier&per_page=25&page={page}",
                t.bolt.id
            ),
            &keys,
        )
        .await;
        assert_eq!(
            props["groups"],
            json!([{ "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 26 }]),
            "page {page}"
        );
        assert_eq!(
            props["receipts"]["data"].as_array().map(Vec::len),
            Some(if page == 1 { 25 } else { 1 })
        );
        assert!(!ids(&props["receipts"]["data"]).contains(&json!(t.r2.id)));
    }
    Ok(())
}
