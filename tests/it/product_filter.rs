//! Sprint 16 slice 5, the shared product filter: Stock → Moves, Purchase orders and Receipts filter
//! by a product picked from the shared catalog (archived and hidden-here ones too), their chip and
//! export text name it "[SKU] Name" (`#id` for a missing one) through `list::product_filter`, and
//! Alpha's filtered lists never show Beta's rows.

use crate::support::{
    TwoCompanies, approved_po, main_location, po_line, product, put_in_groups, receive, receive_po, supplier,
    two_companies,
};
use app::audit;
use app::list;
use app::models::{AuditLog, Company, CompanyProduct, Partner, Product, PurchaseOrder, Receipt, User};
use laravel::model::update;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Alpha buys Hex bolt M8 and Hex nut M8 from Acme Supply: PO1 (bolt) and PO3 (bolt and nut) are
/// received (R1, R3), PO2 (nut) is not. Beta buys the bolt too (BPO, received as BR) and its own
/// Beta widget (WPO, received as WR). Both members manage purchasing and stock in their company.
struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt: Product,
    nut: Product,
    widget: Product,
    po1: PurchaseOrder,
    po2: PurchaseOrder,
    po3: PurchaseOrder,
    r1: Receipt,
    r3: Receipt,
    bpo: PurchaseOrder,
    br: Receipt,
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
    let po3 = approved_po(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "1", "1"), po_line(&nut, "1", "1")],
    )
    .await?;
    let r3 = receive_po(&s.alpha, &po3, &["1", "1"]).await?;

    audit::act_as(&s.beta_user);
    let beta_supply = supplier(&s.beta, "Beta Only Supply").await?;
    let widget = product(&s.beta, "Beta widget", "BW-1").await?;
    let bpo = approved_po(&s.beta, &beta_supply, &s.beta_user, vec![po_line(&bolt, "4", "1")]).await?;
    let br = receive_po(&s.beta, &bpo, &["4"]).await?;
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
        po3,
        r1,
        r3,
        bpo,
        br,
    })
}

async fn props(app: &Application, user: &User, url: &str, keys: &[&str]) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let mut props = json!({});
    for key in keys {
        props[*key] = page.prop(key).cloned().unwrap_or(Value::Null);
    }
    props
}

fn column(rows: &Value, key: &str) -> Vec<Value> {
    rows.as_array()
        .expect("rows")
        .iter()
        .map(|row| row[key].clone())
        .collect()
}

fn numbers(records: &[&str]) -> Vec<Value> {
    records.iter().map(|number| json!(number)).collect()
}

fn chip(product: &Product, label: &str) -> Value {
    json!({ "value": product.id.to_string(), "label": label })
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

async fn archive(product: &Product) -> laravel::Result<Product> {
    let mut product = product.clone();
    audit::transaction(async || {
        update!(product { active: false }).await?;
        Ok(())
    })
    .await?;
    Ok(product)
}

async fn hide_here(company: &Company, product: &Product) -> laravel::Result<()> {
    // Receiving already gave the product this company's row.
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

// --- The helper ----------------------------------------------------------------------------

#[laravel::test]
async fn the_helper_names_any_product_with_its_sku_and_a_missing_one_by_id(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let no_sku = product(&t.s.alpha, "Loose washer", "").await?;

    assert_eq!(list::product_filter(None).await?, None);
    let named = list::product_filter(Some(t.widget.id)).await?.expect("a chip");
    assert_eq!(named.value, t.widget.id.to_string());
    assert_eq!(
        named.label, "[BW-1] Beta widget",
        "products are shared: any one is named"
    );
    assert_eq!(
        list::product_filter(Some(no_sku.id)).await?.expect("a chip").label,
        "Loose washer"
    );
    let missing = list::product_filter(Some(999_999_999)).await?.expect("a chip");
    assert_eq!(missing.label, "#999999999");
    Ok(())
}

// --- The three lists -----------------------------------------------------------------------

#[laravel::test]
async fn moves_filter_by_a_picked_product_on_the_page_and_in_the_export(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let url = format!("/alpha/stock/moves?product={}", t.bolt.id);

    let page = props(&app, mia, &url, &["moves", "productFilter"]).await;
    let rows = &page["moves"]["data"];
    assert_eq!(column(rows, "productId"), [json!(t.bolt.id), json!(t.bolt.id)]);
    assert_eq!(column(rows, "document"), numbers(&[&t.r3.number, &t.r1.number]));
    assert_eq!(page["productFilter"], chip(&t.bolt, "[BOLT-M8] Hex bolt M8"));

    let filters = exported_filters(
        &app,
        mia,
        &t.s.alpha,
        &format!("/alpha/stock/moves/export?product={}", t.bolt.id),
    )
    .await?;
    assert_eq!(filters, "Product [BOLT-M8] Hex bolt M8");
    let sheet = app::http::handlers::stock_move_exports::sheet(
        mia,
        &t.s.alpha,
        &serde_json::from_value(json!({ "product": t.bolt.id })).expect("filters"),
    )
    .await?;
    assert_eq!(sheet.rows.len(), 2, "only the bolt's moves");
    Ok(())
}

#[laravel::test]
async fn purchase_orders_filter_by_a_picked_product_with_group_by_and_in_the_export(
    app: Application,
) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let keys = ["purchaseOrders", "groups", "productFilter"];

    let page = props(
        &app,
        mia,
        &format!("/alpha/purchase-orders?product={}", t.nut.id),
        &keys,
    )
    .await;
    assert_eq!(
        column(&page["purchaseOrders"]["data"], "number"),
        numbers(&[&t.po3.number, &t.po2.number])
    );
    assert_eq!(page["productFilter"], chip(&t.nut, "[NUT-M8] Hex nut M8"));

    let grouped = props(
        &app,
        mia,
        &format!("/alpha/purchase-orders?product={}&group_by=supplier", t.bolt.id),
        &keys,
    )
    .await;
    assert_eq!(
        grouped["groups"],
        json!([{ "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 2 }])
    );
    assert_eq!(
        column(&grouped["purchaseOrders"]["data"], "number").len(),
        2,
        "PO1 and PO3, never Beta's"
    );

    let filters = exported_filters(
        &app,
        mia,
        &t.s.alpha,
        &format!("/alpha/purchase-orders/export?product={}&group_by=supplier", t.bolt.id),
    )
    .await?;
    assert_eq!(filters, "Product [BOLT-M8] Hex bolt M8; grouped by Supplier");
    let sheet = app::http::handlers::purchase_order_exports::sheet(
        &t.s.alpha,
        &serde_json::from_value(json!({ "product": t.bolt.id, "group_by": "supplier" })).expect("filters"),
        None,
    )
    .await?;
    let exported: Vec<String> = sheet.rows.iter().map(|row| format!("{:?}", row[0])).collect();
    assert_eq!(exported.len(), 2);
    assert!(exported.iter().any(|cell| cell.contains(&t.po1.number)));
    assert!(exported.iter().any(|cell| cell.contains(&t.po3.number)));
    Ok(())
}

#[laravel::test]
async fn receipts_filter_by_a_picked_product_with_group_by_and_in_the_export(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let keys = ["receipts", "groups", "productFilter"];

    let page = props(&app, mia, &format!("/alpha/receipts?product={}", t.nut.id), &keys).await;
    assert_eq!(column(&page["receipts"]["data"], "number"), numbers(&[&t.r3.number]));
    assert_eq!(page["productFilter"], chip(&t.nut, "[NUT-M8] Hex nut M8"));

    let grouped = props(
        &app,
        mia,
        &format!("/alpha/receipts?product={}&group_by=supplier", t.bolt.id),
        &keys,
    )
    .await;
    assert_eq!(
        grouped["groups"],
        json!([{ "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 2 }])
    );
    assert_eq!(
        column(&grouped["receipts"]["data"], "number"),
        numbers(&[&t.r3.number, &t.r1.number])
    );

    let filters = exported_filters(
        &app,
        mia,
        &t.s.alpha,
        &format!("/alpha/receipts/export?product={}&group_by=supplier", t.bolt.id),
    )
    .await?;
    assert_eq!(filters, "Product [BOLT-M8] Hex bolt M8; grouped by Supplier");
    let sheet = app::http::handlers::receipt_exports::sheet(
        &t.s.alpha,
        &serde_json::from_value(json!({ "product": t.bolt.id })).expect("filters"),
    )
    .await?;
    assert_eq!(sheet.rows.len(), 2);
    Ok(())
}

// --- Archived and hidden here --------------------------------------------------------------

#[laravel::test]
async fn archived_and_hidden_here_products_are_found_with_archived_1_and_filter(
    app: Application,
) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let nut = archive(&t.nut).await?;
    hide_here(&t.s.alpha, &t.bolt).await?;

    let search = |url: String| {
        let app = app.clone();
        let mia = mia.clone();
        async move {
            let response = app.get(url).acting_as(&mia).header("accept", "application/json").await;
            response.assert_ok();
            response.json()
        }
    };

    // ⌘K and the pickers are unchanged: neither is found.
    assert_eq!(search("/alpha/products/search?q=hex".to_owned()).await, json!([]));

    // The filter's search finds both, marked.
    assert_eq!(
        search("/alpha/products/search?q=hex&archived=1".to_owned()).await,
        json!([
            { "value": t.bolt.id, "label": "Hex bolt M8", "description": "BOLT-M8 · Hidden here" },
            { "value": nut.id, "label": "Hex nut M8", "description": "NUT-M8 · Archived" },
        ])
    );
    // An active product reads as before.
    let washer = product(&t.s.alpha, "Hex washer M8", "WASH-M8").await?;
    assert_eq!(
        search("/alpha/products/search?q=washer&archived=1".to_owned()).await,
        json!([{ "value": washer.id, "label": "Hex washer M8", "description": "WASH-M8" }])
    );
    // Without products:view, still refused.
    let nobody = crate::support::member_in(&t.s.alpha, "Nora Nobody", "nora@example.com", &[]).await?;
    app.get("/alpha/products/search?q=hex&archived=1")
        .acting_as(&nobody)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    // Picked, the archived nut filters each list and keeps its name on the chip.
    let label = chip(&nut, "[NUT-M8] Hex nut M8");
    let moves = props(
        &app,
        mia,
        &format!("/alpha/stock/moves?product={}", nut.id),
        &["moves", "productFilter"],
    )
    .await;
    assert_eq!(column(&moves["moves"]["data"], "productId"), [json!(nut.id)]);
    assert_eq!(moves["productFilter"], label);
    let orders = props(
        &app,
        mia,
        &format!("/alpha/purchase-orders?product={}", nut.id),
        &["purchaseOrders", "productFilter"],
    )
    .await;
    assert_eq!(
        column(&orders["purchaseOrders"]["data"], "number"),
        numbers(&[&t.po3.number, &t.po2.number])
    );
    assert_eq!(orders["productFilter"], label);
    let receipts = props(
        &app,
        mia,
        &format!("/alpha/receipts?product={}", nut.id),
        &["receipts", "productFilter"],
    )
    .await;
    assert_eq!(
        column(&receipts["receipts"]["data"], "number"),
        numbers(&[&t.r3.number])
    );
    assert_eq!(receipts["productFilter"], label);

    // Picked, the bolt hidden here still filters and keeps its name on the chip.
    let moves = props(
        &app,
        mia,
        &format!("/alpha/stock/moves?product={}", t.bolt.id),
        &["moves", "productFilter"],
    )
    .await;
    assert_eq!(
        column(&moves["moves"]["data"], "document"),
        numbers(&[&t.r3.number, &t.r1.number])
    );
    assert_eq!(moves["productFilter"], chip(&t.bolt, "[BOLT-M8] Hex bolt M8"));
    Ok(())
}

// --- Missing ids and isolation -------------------------------------------------------------

#[laravel::test]
async fn a_missing_product_id_is_named_by_id_on_every_chip_and_export(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let missing = json!({ "value": "999999999", "label": "#999999999" });

    for (url, rows, export) in [
        ("/alpha/stock/moves", "moves", "/alpha/stock/moves/export"),
        (
            "/alpha/purchase-orders",
            "purchaseOrders",
            "/alpha/purchase-orders/export",
        ),
        ("/alpha/receipts", "receipts", "/alpha/receipts/export"),
    ] {
        let page = props(&app, mia, &format!("{url}?product=999999999"), &[rows, "productFilter"]).await;
        assert_eq!(page[rows]["data"], json!([]), "{url}");
        assert_eq!(page["productFilter"], missing, "{url}");
        let filters = exported_filters(&app, mia, &t.s.alpha, &format!("{export}?product=999999999")).await?;
        assert_eq!(filters, "Product #999999999", "{export}");
    }
    Ok(())
}

#[laravel::test]
async fn alphas_filtered_lists_never_show_betas_rows(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let stock = main_location(&t.s.beta).await?;
    audit::act_as(&t.s.beta_user);
    receive(&t.s.beta, &t.bolt, &stock, "2", "1").await?;
    audit::act_as(mia);

    // A product both companies buy: only Alpha's rows.
    let moves = props(
        &app,
        mia,
        &format!("/alpha/stock/moves?product={}", t.bolt.id),
        &["moves"],
    )
    .await;
    assert_eq!(
        column(&moves["moves"]["data"], "document"),
        numbers(&[&t.r3.number, &t.r1.number]),
        "Beta's receipt and manual move stay out"
    );
    let orders = props(
        &app,
        mia,
        &format!("/alpha/purchase-orders?product={}&group_by=supplier", t.bolt.id),
        &["purchaseOrders", "groups"],
    )
    .await;
    let listed = column(&orders["purchaseOrders"]["data"], "id");
    assert_eq!(listed, [json!(t.po3.id), json!(t.po1.id)], "never Beta's {}", t.bpo.id);
    assert_eq!(orders["groups"][0]["count"], 2);
    let receipts = props(
        &app,
        mia,
        &format!("/alpha/receipts?product={}&group_by=supplier", t.bolt.id),
        &["receipts", "groups"],
    )
    .await;
    let listed = column(&receipts["receipts"]["data"], "id");
    assert_eq!(listed, [json!(t.r3.id), json!(t.r1.id)], "never Beta's {}", t.br.id);
    assert_eq!(receipts["groups"][0]["count"], 2);

    // A product only Beta buys: the chip may name it (the catalog is shared), but no Beta rows.
    for (url, rows) in [
        ("/alpha/stock/moves", "moves"),
        ("/alpha/purchase-orders", "purchaseOrders"),
        ("/alpha/receipts", "receipts"),
    ] {
        let page = props(
            &app,
            mia,
            &format!("{url}?product={}&group_by=supplier", t.widget.id),
            &[rows, "productFilter", "groups"],
        )
        .await;
        assert_eq!(page[rows]["data"], json!([]), "{url}");
        assert_eq!(page["productFilter"], chip(&t.widget, "[BW-1] Beta widget"), "{url}");
        assert!(!page.to_string().contains("Beta Only Supply"), "{url}");
    }
    Ok(())
}
