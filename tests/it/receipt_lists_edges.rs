//! Purchase → Receipts at the edges (Sprint 15 slice 7): Beta's ids as Alpha's filters, a supplier
//! both companies buy from, the arrows, the Moves Document column, deny overrides and super
//! admins, tampered query values, the Manila day boundary, the export's words and its limit.

use crate::support::{
    TwoCompanies, approved_po, location, main_location, main_warehouse, member_in, po_line, product, put_in_groups,
    read_sheet, receive_po, supplier, two_companies,
};
use app::access::Permission;
use app::audit;
use app::export;
use app::http::handlers::receipt_exports;
use app::models::{AuditLog, Company, Partner, PermissionOverride, Product, Receipt, StockMove, User};
use app::receipt_list::{self, ReceiptListQuery};
use calamine::Data;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

/// Alpha (in Manila) and Beta, a purchase manager in each. Shared Supply (owned by Alpha) sells to
/// both: Alpha receives two POs from it (A1, A2), Beta one (B1). Alpha also buys from Acme (A3).
/// Beta alone buys the Beta widget from Beta Only Supply (B2) into Beta's Shelf Z.
struct Setup {
    s: TwoCompanies,
    shared: Partner,
    acme: Partner,
    beta_only: Partner,
    bolt: Product,
    widget: Product,
    a1: Receipt,
    a2: Receipt,
    a3: Receipt,
    b1: Receipt,
    b2: Receipt,
    beta_shelf: app::models::Location,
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

    let shared = supplier(&s.alpha, "Shared Supply").await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let beta_only = supplier(&s.beta, "Beta Only Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let widget = product(&s.beta, "Beta widget", "BW-1").await?;

    let po = approved_po(&s.alpha, &shared, &s.alpha_user, vec![po_line(&bolt, "3", "1")]).await?;
    let a1 = at(receive_po(&s.alpha, &po, &["3"]).await?, "2026-12-01T01:00:00Z").await?;
    let po = approved_po(&s.alpha, &shared, &s.alpha_user, vec![po_line(&bolt, "2", "1")]).await?;
    let a2 = at(receive_po(&s.alpha, &po, &["2"]).await?, "2026-12-01T02:00:00Z").await?;
    let po = approved_po(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "1")]).await?;
    let a3 = at(receive_po(&s.alpha, &po, &["1"]).await?, "2026-12-01T03:00:00Z").await?;

    audit::act_as(&s.beta_user);
    let beta_shelf = location(&s.beta, &main_warehouse(&s.beta).await?, "Shelf Z").await?;
    let po = approved_po(&s.beta, &shared, &s.beta_user, vec![po_line(&bolt, "4", "1")]).await?;
    let b1 = at(receive_po(&s.beta, &po, &["4"]).await?, "2026-12-01T04:00:00Z").await?;
    let po = approved_po(&s.beta, &beta_only, &s.beta_user, vec![po_line(&widget, "5", "1")]).await?;
    let b2 = app::receiving::receive(
        &s.beta,
        po.id,
        app::receiving::ReceiveInput {
            location_id: beta_shelf.id,
            supplier_reference: None,
            notes: None,
            lines: vec![(
                crate::support::po_lines(&po).await?[0].id,
                "5".parse().expect("a quantity"),
            )],
        },
    )
    .await?;
    let b2 = at(b2, "2026-12-01T05:00:00Z").await?;
    audit::act_as(&s.alpha_user);

    Ok(Setup {
        s,
        shared,
        acme,
        beta_only,
        bolt,
        widget,
        a1,
        a2,
        a3,
        b1,
        b2,
        beta_shelf,
    })
}

async fn at(mut receipt: Receipt, when: &str) -> laravel::Result<Receipt> {
    let when: Timestamp = when.parse().expect("a timestamp");
    update!(receipt { received_at: when }).await?;
    Ok(receipt)
}

async fn props(app: &Application, user: &User, url: &str) -> Value {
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

fn ids_of(rows: &Value) -> Vec<i64> {
    rows.as_array()
        .expect("a list")
        .iter()
        .map(|row| row["id"].as_i64().expect("an id"))
        .collect()
}

/// The receipt ids on the list page, in page order.
async fn listed(app: &Application, user: &User, url: &str) -> Vec<i64> {
    ids_of(&props(app, user, url).await["receipts"]["data"])
}

fn ids(receipts: &[&Receipt]) -> Vec<i64> {
    receipts.iter().map(|receipt| receipt.id).collect()
}

fn query(value: Value) -> ReceiptListQuery {
    serde_json::from_value(value).expect("list query")
}

async fn export_rows(company: &Company, value: Value) -> laravel::Result<Vec<Vec<Data>>> {
    let sheet = receipt_exports::sheet(company, &query(value)).await?;
    let bytes = export::workbook(&sheet, &export::timezone(company))?;
    Ok(read_sheet(&bytes))
}

fn export_request(app: &Application, user: &User, url: &str) -> laravel::testing::TestRequest {
    app.get(url).acting_as(user).header("accept", "application/json")
}

async fn exported() -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .get()
        .await
}

async fn neighbours(app: &Application, user: &User, url: &str) -> Value {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    page.missing("neighbours").deferred("neighbours", &["neighbours"]);
    let page = page.load_deferred_props().await;
    page.prop("neighbours").cloned().expect("a neighbours prop")
}

async fn override_permission(
    company: &Company,
    user: &User,
    permission: Permission,
    granted: bool,
) -> laravel::Result<()> {
    audit::transaction(async || {
        create!(PermissionOverride {
            company_id: company.id,
            user_id: user.id,
            permission: permission.name(),
            granted: granted,
        })
        .await
        .map(|_| ())
    })
    .await
}

// --- Isolation -----------------------------------------------------------------------------

#[laravel::test]
async fn betas_supplier_location_and_product_as_alpha_filters_find_and_name_nothing(
    app: Application,
) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let beta_main = main_location(&t.s.beta).await?;

    for url in [
        format!("/alpha/receipts?supplier={}", t.beta_only.id),
        format!("/alpha/receipts?location={}", t.beta_shelf.id),
        format!("/alpha/receipts?location={}", beta_main.id),
        format!("/alpha/receipts?product={}", t.widget.id),
        format!("/alpha/receipts?product={}&group_by=supplier", t.widget.id),
        format!("/alpha/receipts?location={}&group_by=location", beta_main.id),
    ] {
        let props = props(&app, mia, &url).await;
        assert_eq!(props["receipts"]["total"], 0, "{url}");
        assert_eq!(props["groups"], json!([]), "{url}");
        // Products are a shared catalog: a Beta-only product's name may be on the chip, but no
        // Beta receipt row is listed and neither its supplier nor its location is named.
        let text = props.to_string();
        for beta_name in ["Beta Only Supply", "Shelf Z"] {
            assert!(!text.contains(beta_name), "{url} leaks {beta_name}: {text}");
        }
    }
    let widget_chip = props(&app, mia, &format!("/alpha/receipts?product={}", t.widget.id)).await;
    assert_eq!(
        widget_chip["productFilter"],
        json!({ "value": t.widget.id.to_string(), "label": "[BW-1] Beta widget" })
    );

    // A product both companies received filters to Alpha's receipts only.
    let url = format!("/alpha/receipts?product={}", t.bolt.id);
    assert_eq!(listed(&app, mia, &url).await, ids(&[&t.a3, &t.a2, &t.a1]));
    let filtered = props(&app, mia, &url).await;
    assert_eq!(
        filtered["productFilter"],
        json!({ "value": t.bolt.id.to_string(), "label": "[BOLT-M8] Hex bolt M8" })
    );

    // The options are Alpha's alone.
    let props = props(&app, mia, "/alpha/receipts").await;
    assert_eq!(
        props["suppliers"],
        json!([
            { "value": t.acme.id.to_string(), "label": "Acme Supply" },
            { "value": t.shared.id.to_string(), "label": "Shared Supply" },
        ])
    );
    assert!(!props["locations"].to_string().contains("Shelf Z"));

    // The export: nothing, and its words keep Beta's names out.
    for filters in [
        json!({ "supplier": t.beta_only.id }),
        json!({ "location": t.beta_shelf.id }),
        json!({ "product": t.widget.id }),
    ] {
        assert_eq!(export_rows(&t.s.alpha, filters.clone()).await?.len(), 1, "{filters}");
    }
    assert_eq!(
        receipt_list::describe(
            &t.s.alpha,
            &query(json!({ "supplier": t.beta_only.id, "location": t.beta_shelf.id, "product": t.widget.id }))
        )
        .await?,
        format!(
            "Supplier #{}; Location #{}; Product [BW-1] Beta widget",
            t.beta_only.id, t.beta_shelf.id
        )
    );
    Ok(())
}

#[laravel::test]
async fn a_supplier_both_companies_buy_from_counts_and_lists_only_this_companys_receipts(
    app: Application,
) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    let props = props(&app, mia, "/alpha/receipts?group_by=supplier").await;
    assert_eq!(ids_of(&props["receipts"]["data"]), ids(&[&t.a3, &t.a2, &t.a1]));
    // Summed across Shared Supply's two POs; Beta's B1 from it is not counted.
    assert_eq!(
        props["groups"],
        json!([
            { "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 1 },
            { "key": t.shared.id.to_string(), "label": "Shared Supply", "count": 2 },
        ])
    );
    let url = format!("/alpha/receipts?supplier={}", t.shared.id);
    assert_eq!(listed(&app, mia, &url).await, ids(&[&t.a2, &t.a1]));
    assert_eq!(
        listed(&app, mia, "/alpha/receipts?search=shared").await,
        ids(&[&t.a2, &t.a1])
    );
    // Beta's receipt number is also Alpha's first one: searching it finds Alpha's only.
    let url = format!("/alpha/receipts?search={}", t.b1.number);
    let found = listed(&app, mia, &url).await;
    assert!(!found.contains(&t.b1.id) && !found.contains(&t.b2.id), "{found:?}");

    let rows = export_rows(&t.s.alpha, json!({ "supplier": t.shared.id })).await?;
    assert_eq!(rows.len(), 3, "the header and A2, A1");

    // And Beta's list, grouped, counts only B1 for Shared Supply.
    let props = crate::receipt_lists_edges::props(&app, &t.s.beta_user, "/beta/receipts?group_by=supplier").await;
    assert_eq!(
        props["groups"],
        json!([
            { "key": t.beta_only.id.to_string(), "label": "Beta Only Supply", "count": 1 },
            { "key": t.shared.id.to_string(), "label": "Shared Supply", "count": 1 },
        ])
    );
    Ok(())
}

#[laravel::test]
async fn the_arrows_never_step_into_betas_receipts(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;

    // Shared Supply's receipts in Alpha only.
    let url = format!("/alpha/receipts/{}?supplier={}", t.a1.id, t.shared.id);
    assert_eq!(
        neighbours(&app, mia, &url).await,
        json!({ "position": 2, "total": 2, "previousId": t.a2.id, "nextId": null, "page": 1 })
    );
    // Beta's ids as filters: the receipt isn't in that list, so no arrows.
    for filters in [
        format!("supplier={}", t.beta_only.id),
        format!("location={}", t.beta_shelf.id),
        format!("product={}", t.widget.id),
    ] {
        let url = format!("/alpha/receipts/{}?{filters}", t.a1.id);
        assert_eq!(neighbours(&app, mia, &url).await, Value::Null, "{url}");
    }
    // Grouped by supplier, the arrows follow the grouped order: Acme, then Shared Supply.
    let url = format!("/alpha/receipts/{}?group_by=supplier", t.a2.id);
    assert_eq!(
        neighbours(&app, mia, &url).await,
        json!({ "position": 2, "total": 3, "previousId": t.a3.id, "nextId": t.a1.id, "page": 1 })
    );
    // Beta's receipt through Alpha's URL, with or without filters.
    for url in [
        format!("/alpha/receipts/{}", t.b1.id),
        format!("/alpha/receipts/{}?supplier={}", t.b2.id, t.beta_only.id),
    ] {
        app.get(&url).acting_as(mia).await.assert_not_found();
    }
    Ok(())
}

#[laravel::test]
async fn the_moves_document_never_names_or_links_another_companys_receipt(app: Application) -> laravel::Result<()> {
    let t = setup().await?;

    // A move whose source points at Beta's receipt (tampered: no foreign key holds it).
    let mut tampered = StockMove::query()
        .filter(StockMove::company_id.eq(t.s.alpha.id) & StockMove::source_id.eq(t.a1.id))
        .first_or_fail()
        .await?;
    let tampered_id = tampered.id;
    audit::transaction(async || {
        update!(tampered {
            source_id: Some(t.b2.id)
        })
        .await?;
        Ok(())
    })
    .await?;

    let ivy = member_in(&t.s.alpha, "Ivy Inventory", "ivy@inventory.test", &["inventory_user"]).await?;
    let response = app.get("/alpha/stock/moves").acting_as(&ivy).await;
    let page = response.assert_ok().assert_inertia();
    let rows = page.prop("moves.data").cloned().expect("moves");
    let text = rows.to_string();
    assert!(!text.contains(&format!("/receipts/{}", t.b2.id)), "{text}");
    assert!(!text.contains("/beta/"), "{text}");
    let row = rows
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["id"].as_i64() == Some(tampered_id))
        .cloned()
        .expect("the tampered move");
    assert_eq!(row["document"], Value::Null, "{row}");
    assert!(row.get("documentUrl").is_none(), "{row}");
    // The others still name and link Alpha's own receipts.
    assert!(text.contains(&format!("/alpha/receipts/{}", t.a2.id)), "{text}");

    // Beta's Moves list links Beta's receipts through Beta's URL.
    let bo = member_in(&t.s.beta, "Bo Inventory", "bo@inventory.test", &["inventory_user"]).await?;
    let response = app.get("/beta/stock/moves").acting_as(&bo).await;
    let page = response.assert_ok().assert_inertia();
    let text = page.prop("moves.data").cloned().expect("moves").to_string();
    assert!(text.contains(&format!("/beta/receipts/{}", t.b2.id)), "{text}");
    assert!(!text.contains("/alpha/"), "{text}");
    Ok(())
}

// --- Permissions ---------------------------------------------------------------------------

#[laravel::test]
async fn a_deny_override_on_purchase_orders_view_refuses_the_list_the_page_and_the_export(
    app: Application,
) -> laravel::Result<()> {
    let t = setup().await?;
    let list_user = member_in(&t.s.alpha, "Lou List", "lou@list.test", &["purchase_manager"]).await?;
    let page_user = member_in(&t.s.alpha, "Pat Page", "pat@page.test", &["purchase_manager"]).await?;
    let file_user = member_in(&t.s.alpha, "Fay File", "fay@file.test", &["purchase_manager"]).await?;
    let mover = member_in(&t.s.alpha, "Moe Mover", "moe@mover.test", &["inventory_user"]).await?;
    for user in [&list_user, &page_user, &file_user, &mover] {
        override_permission(&t.s.alpha, user, Permission::PurchaseOrdersView, false).await?;
    }

    app.get("/alpha/receipts")
        .acting_as(&list_user)
        .await
        .assert_forbidden();
    app.get(format!("/alpha/receipts/{}", t.a1.id))
        .acting_as(&page_user)
        .await
        .assert_forbidden();
    export_request(&app, &file_user, "/alpha/receipts/export")
        .await
        .assert_forbidden();
    assert!(exported().await?.is_empty());

    // The Moves list still shows the number, without the link.
    let url = format!("/alpha/stock/moves?product={}", t.bolt.id);
    let response = app.get(&url).acting_as(&mover).await;
    let page = response.assert_ok().assert_inertia();
    let rows = page.prop("moves.data").cloned().expect("moves");
    assert!(rows.to_string().contains(&t.a1.number));
    assert!(!rows.to_string().contains("documentUrl"), "{rows}");
    Ok(())
}

#[laravel::test]
async fn a_deny_override_on_data_export_refuses_only_the_export(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let viewer = member_in(&t.s.alpha, "Val Viewer", "val@viewer.test", &["purchase_manager"]).await?;
    let exporter = member_in(&t.s.alpha, "Eve Export", "eve@export.test", &["purchase_manager"]).await?;
    for user in [&viewer, &exporter] {
        override_permission(&t.s.alpha, user, Permission::DataExport, false).await?;
    }

    assert_eq!(listed(&app, &viewer, "/alpha/receipts").await.len(), 3);
    export_request(&app, &exporter, "/alpha/receipts/export")
        .await
        .assert_forbidden();
    assert!(exported().await?.is_empty());

    // A grant override gives an inventory user (view, no export) the export.
    let granted = member_in(&t.s.alpha, "Gus Granted", "gus@granted.test", &["inventory_user"]).await?;
    override_permission(&t.s.alpha, &granted, Permission::DataExport, true).await?;
    export_request(&app, &granted, "/alpha/receipts/export")
        .await
        .assert_ok();
    assert_eq!(exported().await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_super_admin_who_is_not_a_member_sees_and_exports_and_a_guest_never(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;
    let admin2 = create!(User::factory() { name: "Sue Super", email: "sue@super.test", is_super_admin: true }).await?;

    assert_eq!(
        listed(&app, &admin, "/alpha/receipts").await,
        ids(&[&t.a3, &t.a2, &t.a1])
    );
    app.get(format!("/beta/receipts/{}", t.b2.id))
        .acting_as(&admin)
        .await
        .assert_ok();
    export_request(&app, &admin2, "/alpha/receipts/export")
        .await
        .assert_ok();
    assert_eq!(exported().await?.len(), 1);

    for url in ["/alpha/receipts", "/alpha/receipts/export"] {
        let status = app
            .get(url)
            .header("accept", "application/json")
            .await
            .status()
            .as_u16();
        assert!(status == 401 || status == 302, "guest got {status} on {url}");
    }
    Ok(())
}

// --- Tampered and odd query values ---------------------------------------------------------

#[laravel::test]
async fn tampered_query_values_fall_back_or_find_nothing(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let all = ids(&[&t.a3, &t.a2, &t.a1]);

    // Dropped or defaulted: the whole list, newest first.
    for q in [
        "sort=bogus",
        "sort=number;drop%20table%20receipts",
        "group_by=bogus",
        "per_page=1000",
        "per_page=-1",
        "per_page=abc",
        "supplier=abc",
        "location=1.5",
        "product=99999999999999999999999",
        "from=2026-02-30",
        "to=not-a-day",
        "from=",
        "search=",
        "page=-3",
        "page=abc",
    ] {
        let props = props(&app, mia, &format!("/alpha/receipts?{q}")).await;
        assert_eq!(ids_of(&props["receipts"]["data"]), all, "{q}");
        assert_eq!(props["groups"], json!([]), "{q}");
    }
    let props_1000 = props(&app, mia, "/alpha/receipts?per_page=1000").await;
    assert_eq!(props_1000["receipts"]["per_page"], 50);

    // Nothing found, never an error.
    for q in [
        "supplier=-1".to_owned(),
        "location=0".to_owned(),
        "product=999999999".to_owned(),
        "from=2026-12-05&to=2026-12-01".to_owned(),
        "from=9999-12-31&to=9999-12-31".to_owned(),
        "to=0001-01-01".to_owned(),
        "page=99".to_owned(),
        format!("search={}", "x".repeat(1000)),
        "search=%27%3B%20drop%20table%20receipts%3B%20--".to_owned(),
        "search=%25".to_owned(),
        "search=_".to_owned(),
        "search=%5C".to_owned(),
        "search=RCPT%25".to_owned(),
        "search=R_PT".to_owned(),
    ] {
        let url = format!("/alpha/receipts?{q}");
        assert!(listed(&app, mia, &url).await.is_empty(), "{q}");
    }
    // The table is still there, and the long search is cut, not dropped.
    assert_eq!(listed(&app, mia, "/alpha/receipts").await, all);
    let long = format!("acme{}", "x".repeat(996));
    let props_long = props(&app, mia, &format!("/alpha/receipts?search={long}")).await;
    assert_eq!(props_long["receipts"]["total"], 0);
    assert_eq!(props_long["filters"]["search"], long, "the box keeps what was typed");

    // The export takes the same values without failing.
    for q in [
        "sort=bogus&per_page=7&group_by=x&supplier=abc&from=soon",
        "search=%25",
        "from=9999-12-31",
    ] {
        let other = member_in(
            &t.s.alpha,
            "Xi Export",
            &format!("xi{}@export.test", q.len()),
            &["purchase_manager"],
        )
        .await?;
        export_request(&app, &other, &format!("/alpha/receipts/export?{q}"))
            .await
            .assert_ok();
    }
    Ok(())
}

#[laravel::test]
async fn page_two_and_its_arrows_and_group_counts_cover_every_page(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    // 25 more Acme receipts: 28 receipts in all, Acme 26 of them.
    let mut more = Vec::new();
    for _ in 0..25 {
        let po = approved_po(&t.s.alpha, &t.acme, mia, vec![po_line(&t.bolt, "1", "1")]).await?;
        more.push(receive_po(&t.s.alpha, &po, &["1"]).await?);
    }

    let props = props(&app, mia, "/alpha/receipts?per_page=25&page=2").await;
    assert_eq!(ids_of(&props["receipts"]["data"]), ids(&[&t.a3, &t.a2, &t.a1]));
    assert_eq!(props["receipts"]["total"], 28);

    let props =
        crate::receipt_lists_edges::props(&app, mia, "/alpha/receipts?per_page=25&page=2&group_by=supplier").await;
    // Acme's 26 come first (by name), so page 2 holds Acme's last and Shared Supply's two.
    assert_eq!(
        props["groups"],
        json!([
            { "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 26 },
            { "key": t.shared.id.to_string(), "label": "Shared Supply", "count": 2 },
        ])
    );
    let next = props["receipts"]["links"].to_string();
    assert!(
        next.contains("group_by=supplier") && next.contains("per_page=25") && next.contains("/alpha/receipts"),
        "{next}"
    );

    // The arrows name the page the receipt sits on.
    let url = format!("/alpha/receipts/{}?per_page=25", t.a1.id);
    assert_eq!(
        neighbours(&app, mia, &url).await,
        json!({ "position": 28, "total": 28, "previousId": t.a2.id, "nextId": null, "page": 2 })
    );
    Ok(())
}

// --- Dates ---------------------------------------------------------------------------------

#[laravel::test]
async fn a_manila_day_starts_at_exactly_midnight(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    // 3 Dec 00:00:00 in Manila, and the moment before it.
    let midnight = at(t.a1.clone(), "2026-12-02T16:00:00Z").await?;
    let before = at(t.a2.clone(), "2026-12-02T15:59:59.999999Z").await?;

    assert_eq!(
        listed(&app, mia, "/alpha/receipts?from=2026-12-03&to=2026-12-03").await,
        ids(&[&midnight])
    );
    assert_eq!(
        listed(&app, mia, "/alpha/receipts?from=2026-12-02&to=2026-12-02").await,
        ids(&[&before])
    );
    let rows = export_rows(&t.s.alpha, json!({ "from": "2026-12-03" })).await?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1][0].to_string(), midnight.number);
    Ok(())
}

#[laravel::test]
async fn an_unreadable_company_timezone_counts_days_in_utc(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mut alpha = t.s.alpha.clone();
    audit::transaction(async || {
        update!(alpha { timezone: "Not/AZone" }).await?;
        Ok(())
    })
    .await?;
    let late = at(t.a1.clone(), "2026-12-02T23:30:00Z").await?;

    assert_eq!(
        listed(&app, &t.s.alpha_user, "/alpha/receipts?from=2026-12-02&to=2026-12-02").await,
        ids(&[&late])
    );
    let rows = export_rows(&alpha, json!({})).await?;
    assert_eq!(rows[0][3].to_string(), "Received at (UTC)");
    Ok(())
}

// --- The export ----------------------------------------------------------------------------

#[laravel::test]
async fn describe_names_each_filter_and_sort_in_words(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let stock = main_location(&t.s.alpha).await?;
    let describe = |value: Value| {
        let company = t.s.alpha.clone();
        async move { receipt_list::describe(&company, &query(value)).await }
    };

    assert_eq!(
        describe(json!({ "search": "say \"hi\"" })).await?,
        "Search \"say \"hi\"\""
    );
    assert_eq!(
        describe(json!({ "search": "y".repeat(150) })).await?,
        format!("Search \"{}\"", "y".repeat(100))
    );
    assert_eq!(
        describe(json!({ "supplier": t.shared.id })).await?,
        "Supplier Shared Supply"
    );
    assert_eq!(describe(json!({ "location": stock.id })).await?, "Location WH/Stock");
    assert_eq!(
        describe(json!({ "product": t.bolt.id })).await?,
        "Product [BOLT-M8] Hex bolt M8"
    );
    assert_eq!(describe(json!({ "from": "2026-12-01" })).await?, "From 2026-12-01");
    assert_eq!(describe(json!({ "to": "2026-12-31" })).await?, "To 2026-12-31");
    assert_eq!(
        describe(json!({ "group_by": "location" })).await?,
        "grouped by Location"
    );
    assert_eq!(
        describe(json!({ "group_by": "supplier" })).await?,
        "grouped by Supplier"
    );
    assert_eq!(describe(json!({ "sort": "-number" })).await?, "sorted by Number (Z–A)");
    assert_eq!(
        describe(json!({ "sort": "received" })).await?,
        "sorted by Received at (oldest first)"
    );
    // Values the list drops are left out of the words too.
    assert_eq!(
        describe(json!({ "sort": "bogus", "group_by": "x", "per_page": 7 })).await?,
        "No filters"
    );
    Ok(())
}

#[laravel::test]
async fn a_receipt_without_a_user_reads_removed_user_in_the_export(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mut orphan = t.a3.clone();
    update!(orphan { received_by: None }).await?;

    let rows = export_rows(&t.s.alpha, json!({})).await?;
    assert_eq!(rows[1][0].to_string(), t.a3.number);
    assert_eq!(rows[1][5], Data::String("Removed user".into()));
    assert_eq!(rows[2][5], Data::String("Mia Member".into()));
    Ok(())
}

#[laravel::test]
async fn the_eleventh_export_in_a_minute_gets_429_and_writes_nothing(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let other = member_in(&t.s.alpha, "Oli Other", "oli@other.test", &["purchase_manager"]).await?;
    let file = "/alpha/receipts/export";
    app.freeze_time();

    for _ in 0..10 {
        export_request(&app, &t.s.alpha_user, file).await.assert_ok();
    }
    export_request(&app, &t.s.alpha_user, file).await.assert_status(429);
    assert_eq!(exported().await?.len(), 10);
    // The list isn't limited, and someone else isn't held up.
    listed(&app, &t.s.alpha_user, "/alpha/receipts").await;
    export_request(&app, &other, file).await.assert_ok();

    app.travel(1.minutes());
    export_request(&app, &t.s.alpha_user, file).await.assert_ok();
    assert_eq!(exported().await?.len(), 12);
    Ok(())
}
