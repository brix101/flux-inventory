//! Sprint 14 slice 6, the Purchase orders list, edge cases: isolation of every part of the page
//! and the export, one user per permission case, combined filters, literal search, ties and
//! empty dates in the sort, page sizes, odd URLs, the export's cells, history entry and throttle,
//! and the PO page's arrows following the list.

use crate::support::{
    TwoCompanies, cell_format, customer, member_in, po_line, product, purchase_order, put_in_groups, read_sheet,
    set_po_state, supplier, two_companies,
};
use app::export;
use app::http::handlers::purchase_order_exports;
use app::models::{AuditLog, Company, Partner, PoState, Product, PurchaseOrder, User};
use app::purchase_order_list::{self, PurchaseOrderListQuery};
use calamine::Data;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

/// Both members manage purchasing in their own company. Alpha buys from Acme Supply and Bolt
/// Works; Beta from Beta Only Supply (owned by Beta), and `beta_part` is a product owned by Beta
/// that only Beta's POs use.
struct Setup {
    s: TwoCompanies,
    acme: Partner,
    bolt_works: Partner,
    beta_only: Partner,
    bolt: Product,
    nut: Product,
    beta_part: Product,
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
    let beta_part = product(&s.beta, "Beta gasket", "BETA-GSK").await?;
    Ok(Setup {
        s,
        acme,
        bolt_works,
        beta_only,
        bolt,
        nut,
        beta_part,
    })
}

async fn order(
    company: &Company,
    supplier: &Partner,
    creator: &User,
    product: &Product,
    price: &str,
) -> laravel::Result<PurchaseOrder> {
    purchase_order(company, supplier, creator, vec![po_line(product, "1", price)]).await
}

async fn set_expected(order: &PurchaseOrder, date: &str) -> laravel::Result<()> {
    let mut order = order.clone();
    let date: Date = date.parse().expect("a date");
    app::audit::transaction(async || {
        update!(order {
            expected_date: Some(date)
        })
        .await?;
        Ok(())
    })
    .await
}

async fn props(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let mut props = json!({});
    for key in ["purchaseOrders", "groups", "filters", "suppliers", "productFilter"] {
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

async fn listed(app: &Application, user: &User, url: &str) -> Vec<String> {
    column(&props(app, user, url).await["purchaseOrders"]["data"], "number")
}

fn ids_of(rows: &Value) -> Vec<i64> {
    rows.as_array()
        .expect("a list")
        .iter()
        .map(|row| row["id"].as_i64().expect("an id"))
        .collect()
}

fn query(value: Value) -> PurchaseOrderListQuery {
    serde_json::from_value(value).expect("list query")
}

async fn export_rows(company: &Company, value: Value) -> laravel::Result<Vec<Vec<Data>>> {
    let sheet = purchase_order_exports::sheet(company, &query(value), None).await?;
    let bytes = export::workbook(&sheet, &export::timezone(company))?;
    Ok(read_sheet(&bytes))
}

fn first_column(rows: &[Vec<Data>]) -> Vec<String> {
    rows[1..].iter().map(|row| row[0].to_string()).collect()
}

fn numbers(orders: &[&PurchaseOrder]) -> Vec<String> {
    orders.iter().map(|order| order.number.clone()).collect()
}

async fn exported_entries() -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .get()
        .await
}

fn export_request(app: &Application, user: &User, url: &str) -> laravel::testing::TestRequest {
    app.get(url).acting_as(user).header("accept", "application/json")
}

// --- Isolation -----------------------------------------------------------------------------

#[laravel::test]
async fn betas_pos_and_beta_only_data_never_reach_alphas_page_or_export(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let alphas = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "10").await?;
    let mut betas = Vec::new();
    for _ in 0..3 {
        betas.push(order(&t.s.beta, &t.beta_only, &t.s.beta_user, &t.beta_part, "99").await?);
    }
    // Beta buys from Bolt Works too: Alpha never bought from it, so Alpha isn't offered it.
    order(&t.s.beta, &t.bolt_works, &t.s.beta_user, &t.bolt, "5").await?;
    set_po_state(&betas[0], PoState::ToApprove).await?;
    let user = &t.s.alpha_user;
    let beta_third = &betas[2].number;

    for url in [
        "/alpha/purchase-orders".to_owned(),
        "/alpha/purchase-orders?group_by=state".to_owned(),
        "/alpha/purchase-orders?group_by=supplier".to_owned(),
        "/alpha/purchase-orders?to_approve=1".to_owned(),
        format!("/alpha/purchase-orders?supplier={}", t.beta_only.id),
        format!("/alpha/purchase-orders?supplier={}", t.bolt_works.id),
        format!("/alpha/purchase-orders?product={}", t.beta_part.id),
        format!("/alpha/purchase-orders?search={beta_third}"),
        "/alpha/purchase-orders?search=Beta%20Only".to_owned(),
    ] {
        let props = props(&app, user, &url).await;
        let rows = &props["purchaseOrders"]["data"];
        let ids = ids_of(rows);
        for beta in &betas {
            assert!(!ids.contains(&beta.id), "{url}: {ids:?}");
        }
        let everything = props.to_string();
        assert!(!everything.contains("Beta Only Supply"), "{url}: {everything}");
        assert!(
            props["suppliers"] == json!([{ "value": t.acme.id.to_string(), "label": "Acme Supply" }]),
            "{url}: {}",
            props["suppliers"]
        );
        let total = props["purchaseOrders"]["total"].as_i64().expect("a total");
        assert!(total <= 1, "{url}: {total}");
        if url.ends_with("group_by=state") {
            assert_eq!(
                props["groups"],
                json!([{ "key": "draft", "label": "Draft", "count": 1 }])
            );
        }
        if url.ends_with("group_by=supplier") {
            assert_eq!(
                props["groups"],
                json!([{ "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 1 }])
            );
        }
    }
    assert_eq!(
        listed(&app, user, &format!("/alpha/purchase-orders?search={beta_third}")).await,
        Vec::<String>::new(),
        "Alpha has one PO, so Beta's third number matches nothing"
    );
    assert_eq!(
        listed(&app, user, "/alpha/purchase-orders?to_approve=1").await,
        Vec::<String>::new()
    );
    assert_eq!(
        listed(&app, user, "/alpha/purchase-orders").await,
        [alphas.number.as_str()]
    );

    for filters in [
        json!({}),
        json!({ "supplier": t.beta_only.id }),
        json!({ "product": t.beta_part.id }),
        json!({ "search": beta_third }),
        json!({ "to_approve": "1" }),
        json!({ "group_by": "supplier" }),
    ] {
        let rows = export_rows(&t.s.alpha, filters.clone()).await?;
        let text = format!("{rows:?}");
        assert!(!text.contains("Beta Only Supply"), "{filters}: {text}");
        assert!(rows.len() <= 2, "{filters}: {text}");
    }

    // Beta's PO page and its arrows aren't reachable from Alpha.
    let status = app
        .get(format!("/alpha/purchase-orders/{}", betas[0].id))
        .acting_as(user)
        .await
        .status()
        .as_u16();
    assert!(status == 403 || status == 404, "Beta's PO through Alpha gave {status}");

    Ok(())
}

#[laravel::test]
async fn a_member_of_both_sees_each_companys_own_list(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let both = member_in(&t.s.alpha, "Bo Both", "bo@both.test", &["purchase_manager"]).await?;
    crate::support::join(&t.s.beta, &both).await?;
    put_in_groups(&t.s.beta, &both, &["purchase_manager"]).await?;
    let alphas = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1").await?;
    let betas = order(&t.s.beta, &t.beta_only, &t.s.beta_user, &t.bolt, "2").await?;

    let alpha_ids = ids_of(&props(&app, &both, "/alpha/purchase-orders").await["purchaseOrders"]["data"]);
    let beta_ids = ids_of(&props(&app, &both, "/beta/purchase-orders").await["purchaseOrders"]["data"]);
    assert_eq!(alpha_ids, [alphas.id]);
    assert_eq!(beta_ids, [betas.id]);

    Ok(())
}

// --- Permissions ---------------------------------------------------------------------------

#[laravel::test]
async fn each_user_gets_what_their_permissions_allow(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1").await?;
    let list = "/alpha/purchase-orders";
    let file = "/alpha/purchase-orders/export";

    // May export, but no purchase-orders:view.
    let seller = member_in(&t.s.alpha, "Ivy Sales", "ivy@sales.test", &["sales_manager"]).await?;
    app.get(list).acting_as(&seller).await.assert_forbidden();
    let seller2 = member_in(&t.s.alpha, "Ivo Sales", "ivo@sales.test", &["sales_manager"]).await?;
    export_request(&app, &seller2, file).await.assert_forbidden();

    // Views POs but may not export.
    let viewer = member_in(&t.s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    export_request(&app, &viewer, file).await.assert_forbidden();

    // No group at all.
    let nobody = member_in(&t.s.alpha, "Ned None", "ned@none.test", &[]).await?;
    app.get(list).acting_as(&nobody).await.assert_forbidden();
    let nobody2 = member_in(&t.s.alpha, "Nia None", "nia@none.test", &[]).await?;
    export_request(&app, &nobody2, file).await.assert_forbidden();
    assert!(exported_entries().await?.is_empty(), "refused exports write nothing");

    // A purchase manager may do both.
    let manager = member_in(&t.s.alpha, "Max Manager", "max@manager.test", &["purchase_manager"]).await?;
    props(&app, &manager, list).await;
    let manager2 = member_in(&t.s.alpha, "Moe Manager", "moe@manager.test", &["purchase_manager"]).await?;
    export_request(&app, &manager2, file).await.assert_ok();

    // A super admin may do both, without any group.
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;
    assert_eq!(props(&app, &admin, list).await["purchaseOrders"]["total"], 1);
    let admin2 = create!(User::factory() { name: "Sue Super", email: "sue@super.test", is_super_admin: true }).await?;
    export_request(&app, &admin2, file).await.assert_ok();
    assert_eq!(exported_entries().await?.len(), 2);

    // A guest is never let in.
    let status = app
        .get(list)
        .header("accept", "application/json")
        .await
        .status()
        .as_u16();
    assert!(status == 401 || status == 302, "guest got {status}");

    Ok(())
}

// --- Search and filters --------------------------------------------------------------------

#[laravel::test]
async fn filters_combine_and_search_matches_number_and_name_in_any_case(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let a1 = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1").await?;
    let a2 = purchase_order(
        &t.s.alpha,
        &t.acme,
        &t.s.alpha_user,
        vec![po_line(&t.bolt, "1", "1"), po_line(&t.nut, "1", "1")],
    )
    .await?;
    set_po_state(&a2, PoState::ToApprove).await?;
    let b1 = order(&t.s.alpha, &t.bolt_works, &t.s.alpha_user, &t.bolt, "1").await?;
    set_po_state(&b1, PoState::ToApprove).await?;
    let b2 = order(&t.s.alpha, &t.bolt_works, &t.s.alpha_user, &t.nut, "1").await?;
    let user = &t.s.alpha_user;
    let url = |q: &str| format!("/alpha/purchase-orders?{q}");

    // Supplier + state + product.
    assert_eq!(
        listed(
            &app,
            user,
            &url(&format!("supplier={}&state=to_approve&product={}", t.acme.id, t.nut.id))
        )
        .await,
        [a2.number.as_str()]
    );
    assert_eq!(
        listed(&app, user, &url(&format!("supplier={}&to_approve=1", t.bolt_works.id))).await,
        [b1.number.as_str()]
    );
    assert_eq!(
        listed(
            &app,
            user,
            &url(&format!("product={}&to_approve=1&sort=number", t.bolt.id))
        )
        .await,
        numbers(&[&a2, &b1])
    );
    assert!(
        listed(
            &app,
            user,
            &url(&format!(
                "supplier={}&product={}&state=to_approve",
                t.bolt_works.id, t.nut.id
            ))
        )
        .await
        .is_empty()
    );
    // Search with a filter: the supplier name and a supplier filter that disagree match nothing.
    assert!(
        listed(&app, user, &url(&format!("search=acme&supplier={}", t.bolt_works.id)))
            .await
            .is_empty()
    );
    assert_eq!(
        listed(&app, user, &url("search=WORKS&state=draft")).await,
        [b2.number.as_str()]
    );

    // The number in any case, whole or in part.
    let number = a1.number.to_lowercase();
    assert_eq!(
        listed(&app, user, &url(&format!("search={number}"))).await,
        [a1.number.as_str()]
    );
    let middle = &a1.number[1..a1.number.len() - 1];
    assert!(
        listed(&app, user, &url(&format!("search={middle}")))
            .await
            .contains(&a1.number)
    );
    // The supplier name in part, any case.
    assert_eq!(
        listed(&app, user, &url("search=cME%20sUP&sort=number")).await,
        numbers(&[&a1, &a2])
    );
    // An empty search lists everything.
    assert_eq!(listed(&app, user, &url("search=")).await.len(), 4);

    Ok(())
}

#[laravel::test]
async fn search_is_cut_to_100_characters_and_matches_wildcards_literally(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let long_name = format!("{}Z", "L".repeat(100));
    let long = supplier(&t.s.alpha, &long_name).await?;
    let percent = supplier(&t.s.alpha, "50% off_Parts").await?;
    let by_long = order(&t.s.alpha, &long, &t.s.alpha_user, &t.bolt, "1").await?;
    let by_percent = order(&t.s.alpha, &percent, &t.s.alpha_user, &t.bolt, "1").await?;
    order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1").await?;
    let user = &t.s.alpha_user;
    let url = |search: &str| format!("/alpha/purchase-orders?search={search}");

    // The first 100 characters match; what follows is cut, not compared.
    let cut = format!("{}QQQQQ", "L".repeat(100));
    assert_eq!(listed(&app, user, &url(&cut)).await, [by_long.number.as_str()]);
    let props = props(&app, user, &url(&cut)).await;
    assert_eq!(props["filters"]["search"], cut, "the URL keeps what was typed");

    // `%` and `_` are characters, not wildcards.
    assert_eq!(listed(&app, user, &url("%25")).await, [by_percent.number.as_str()]);
    assert_eq!(listed(&app, user, &url("_")).await, [by_percent.number.as_str()]);
    assert_eq!(
        listed(&app, user, &url("50%25%20off_")).await,
        [by_percent.number.as_str()]
    );
    assert!(listed(&app, user, &url("5_%25")).await.is_empty());
    assert!(listed(&app, user, &url("%5C")).await.is_empty());
    assert!(listed(&app, user, &url("%27%20OR%201%3D1%20--")).await.is_empty());

    // The export uses the same cut search.
    let rows = export_rows(&t.s.alpha, json!({ "search": cut })).await?;
    assert_eq!(first_column(&rows), [by_long.number.as_str()]);

    Ok(())
}

#[laravel::test]
async fn odd_or_unknown_params_are_ignored_without_an_error(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let first = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1").await?;
    let second = order(&t.s.alpha, &t.bolt_works, &t.s.alpha_user, &t.bolt, "2").await?;
    let newest_first = numbers(&[&second, &first]);
    let user = &t.s.alpha_user;

    for q in [
        "foo=bar",
        "sort=bogus",
        "sort=",
        "group_by=product",
        "per_page=abc",
        "per_page=7",
        "per_page=-1",
        "supplier=abc",
        "supplier=9223372036854775808",
        "product=1.5",
        "to_approve=yes",
        "to_approve=0",
        "state=",
        "state=DRAFT",
        "page=abc",
        "page=0",
        "page=-3",
        "supplier[]=1",
    ] {
        let numbers = listed(&app, user, &format!("/alpha/purchase-orders?{q}")).await;
        assert_eq!(numbers, newest_first, "{q}");
    }
    // A missing supplier or product id shows nothing, without an error.
    assert!(
        listed(&app, user, "/alpha/purchase-orders?supplier=999999999")
            .await
            .is_empty()
    );
    assert!(listed(&app, user, "/alpha/purchase-orders?product=-1").await.is_empty());
    let props = props(&app, user, "/alpha/purchase-orders?product=999999999").await;
    assert_eq!(
        props["productFilter"],
        json!({ "value": "999999999", "label": "#999999999" })
    );
    // A page past the end is empty, not an error.
    assert!(listed(&app, user, "/alpha/purchase-orders?page=99999").await.is_empty());

    // The export ignores the same odd values.
    let ok = export_request(
        &app,
        user,
        "/alpha/purchase-orders/export?sort=bogus&per_page=7&foo=1&group_by=x",
    )
    .await;
    ok.assert_ok();

    Ok(())
}

// --- Group by, sort and page sizes ---------------------------------------------------------

#[laravel::test]
async fn group_by_supplier_counts_every_page_and_keeps_filters_in_links(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    for n in 0..30 {
        let supplier = if n % 3 == 0 { &t.acme } else { &t.bolt_works };
        order(&t.s.alpha, supplier, &t.s.alpha_user, &t.bolt, "1").await?;
    }
    let user = &t.s.alpha_user;

    let first = props(&app, user, "/alpha/purchase-orders?group_by=supplier&per_page=25").await;
    assert_eq!(
        first["groups"],
        json!([
            { "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 10 },
            { "key": t.bolt_works.id.to_string(), "label": "Bolt Works", "count": 20 },
        ])
    );
    let next = first["purchaseOrders"]["next_page_url"].as_str().expect("a next page");
    assert!(next.starts_with("/alpha/purchase-orders?"), "{next}");
    assert!(
        next.contains("group_by=supplier") && next.contains("per_page=25"),
        "{next}"
    );

    let second = props(
        &app,
        user,
        "/alpha/purchase-orders?group_by=supplier&per_page=25&page=2",
    )
    .await;
    assert_eq!(
        second["groups"],
        json!([{ "key": t.bolt_works.id.to_string(), "label": "Bolt Works", "count": 20 }])
    );
    assert_eq!(second["purchaseOrders"]["data"].as_array().map(Vec::len), Some(5));

    // With a filter, the counts follow it.
    let filtered = props(&app, user, "/alpha/purchase-orders?group_by=supplier&search=acme").await;
    assert_eq!(
        filtered["groups"],
        json!([{ "key": t.acme.id.to_string(), "label": "Acme Supply", "count": 10 }])
    );

    Ok(())
}

#[laravel::test]
async fn sorts_break_ties_newest_first_and_put_missing_dates_last(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    // Same moment for all, so only the id tells "newest" apart.
    app.freeze_time();
    let a = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "5").await?;
    let b = order(&t.s.alpha, &t.bolt_works, &t.s.alpha_user, &t.bolt, "5").await?;
    let c = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1").await?;
    let d = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "5").await?;
    let e = order(&t.s.alpha, &t.bolt_works, &t.s.alpha_user, &t.bolt, "9").await?;
    set_expected(&b, "2027-01-10").await?;
    set_expected(&d, "2027-01-10").await?;
    set_expected(&e, "2027-01-05").await?;
    set_po_state(&c, PoState::Approved).await?;
    let user = &t.s.alpha_user;
    let url = |q: &str| format!("/alpha/purchase-orders?{q}");

    assert_eq!(listed(&app, user, &url("")).await, numbers(&[&e, &d, &c, &b, &a]));
    assert_eq!(
        listed(&app, user, &url("sort=-created")).await,
        numbers(&[&e, &d, &c, &b, &a])
    );
    assert_eq!(
        listed(&app, user, &url("sort=created")).await,
        numbers(&[&a, &b, &c, &d, &e])
    );
    assert_eq!(
        listed(&app, user, &url("sort=-number")).await,
        numbers(&[&e, &d, &c, &b, &a])
    );
    assert_eq!(
        listed(&app, user, &url("sort=total")).await,
        numbers(&[&c, &d, &b, &a, &e])
    );
    assert_eq!(
        listed(&app, user, &url("sort=-total")).await,
        numbers(&[&e, &d, &b, &a, &c])
    );
    // Same date: newest first; no date: last either way, newest first.
    assert_eq!(
        listed(&app, user, &url("sort=expected")).await,
        numbers(&[&e, &d, &b, &c, &a])
    );
    assert_eq!(
        listed(&app, user, &url("sort=-expected")).await,
        numbers(&[&d, &b, &e, &c, &a])
    );
    // Group by first, then the sort.
    assert_eq!(
        listed(&app, user, &url("group_by=state&sort=-total")).await,
        numbers(&[&e, &d, &b, &a, &c])
    );
    assert_eq!(
        listed(&app, user, &url("group_by=supplier&sort=expected")).await,
        numbers(&[&d, &c, &a, &e, &b])
    );

    // The page says "Not set" from a null, never a made-up date.
    let rows = props(&app, user, &url("sort=expected")).await["purchaseOrders"]["data"].clone();
    assert_eq!(rows[0]["expectedDate"], "2027-01-05");
    assert!(rows[4]["expectedDate"].is_null());

    Ok(())
}

#[laravel::test]
async fn page_sizes_are_25_50_or_100(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    for _ in 0..60 {
        order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1").await?;
    }
    let user = &t.s.alpha_user;

    for (q, per_page, on_page) in [
        ("", 50, 50),
        ("per_page=25", 25, 25),
        ("per_page=50", 50, 50),
        ("per_page=100", 100, 60),
        ("per_page=1000", 50, 50),
        ("per_page=0", 50, 50),
    ] {
        let props = props(&app, user, &format!("/alpha/purchase-orders?{q}")).await;
        let page = &props["purchaseOrders"];
        assert_eq!(page["per_page"], per_page, "{q}");
        assert_eq!(page["total"], 60, "{q}");
        assert_eq!(page["data"].as_array().map(Vec::len), Some(on_page), "{q}");
    }
    // The last page of 25 holds the rest.
    let last = props(&app, user, "/alpha/purchase-orders?per_page=25&page=3").await;
    assert_eq!(last["purchaseOrders"]["data"].as_array().map(Vec::len), Some(10));

    Ok(())
}

// --- The export ----------------------------------------------------------------------------

#[laravel::test]
async fn export_cells_hold_numbers_dates_and_names_as_the_page_shows_them(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    // 16:30 UTC on March 31st is 00:30 on April 1st in Manila.
    app.travel_to("2027-03-31T16:30:00Z".parse::<Timestamp>().expect("a moment"));
    let thirds = purchase_order(
        &t.s.alpha,
        &t.acme,
        &t.s.alpha_user,
        vec![po_line(&t.bolt, "3", "0.3333"), po_line(&t.nut, "1", "1234567.005")],
    )
    .await?;
    set_expected(&thirds, "2027-04-15").await?;
    app.travel(1.minutes());
    let plain = order(&t.s.alpha, &t.bolt_works, &t.s.alpha_user, &t.bolt, "7").await?;
    set_po_state(&plain, PoState::Cancelled).await?;

    let sheet = purchase_order_exports::sheet(&t.s.alpha, &query(json!({ "sort": "created" })), None).await?;
    let bytes = export::workbook(&sheet, &export::timezone(&t.s.alpha))?;
    let rows = read_sheet(&bytes);
    assert_eq!(rows.len(), 3);

    assert_eq!(rows[1][0], Data::String(thirds.number.clone()));
    assert_eq!(rows[1][1], Data::String("Acme Supply".into()));
    let Data::DateTime(created) = &rows[1][2] else {
        panic!("expected a date, got {:?}", rows[1][2]);
    };
    let (year, month, day, hour, minute, _, _) = created.to_ymd_hms_milli();
    assert_eq!((year, month, day, hour, minute), (2027, 4, 1, 0, 30));
    assert_eq!(rows[1][3], Data::String("2027-04-15".into()));
    assert_eq!(rows[1][4], Data::String("Draft".into()));
    // 3 × 0.3333 = 0.9999 → 1.00; 1,234,567.005 → 1,234,567.01 (half up); total 1,234,568.01.
    assert_eq!(rows[1][5], Data::Float(1_234_568.01));
    assert_eq!(cell_format(&bytes, "F2"), "#,##0.00");
    assert_eq!(rows[1][6], Data::String("Mia Member".into()));

    assert_eq!(rows[2][3], Data::Empty, "no expected date: an empty cell");
    assert_eq!(rows[2][4], Data::String("Cancelled".into()));
    assert_eq!(rows[2][5], Data::Float(7.0));

    // The page sends the same total as text with 2 decimals.
    let props = props(&app, &t.s.alpha_user, "/alpha/purchase-orders?sort=created").await;
    assert_eq!(props["purchaseOrders"]["data"][0]["total"], "1234568.01");
    assert_eq!(props["purchaseOrders"]["data"][1]["total"], "7.00");

    Ok(())
}

#[laravel::test]
async fn the_export_entry_counts_every_filtered_row_and_names_the_filters(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    for n in 0..60 {
        let supplier = if n % 2 == 0 { &t.acme } else { &t.bolt_works };
        order(&t.s.alpha, supplier, &t.s.alpha_user, &t.bolt, "1").await?;
    }
    order(&t.s.beta, &t.beta_only, &t.s.beta_user, &t.bolt, "1").await?;

    let url = format!(
        "/alpha/purchase-orders/export?supplier={}&product={}&group_by=supplier&sort=number&per_page=25&page=2",
        t.bolt_works.id, t.bolt.id
    );
    export_request(&app, &t.s.alpha_user, &url).await.assert_ok();

    let entries = exported_entries().await?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].company_id, Some(t.s.alpha.id));
    let changes: Vec<(String, Option<String>, Option<String>)> = entries[0]
        .changes
        .0
        .iter()
        .map(|change| (change.field.clone(), change.old.clone(), change.new.clone()))
        .collect();
    assert_eq!(
        changes,
        [
            ("List".to_owned(), None, Some("Purchase orders".to_owned())),
            (
                "Filters".to_owned(),
                None,
                Some(
                    "Supplier Bolt Works; Product [BOLT-M8] Hex bolt M8; grouped by Supplier; sorted by Number (A–Z)"
                        .to_owned()
                )
            ),
            ("Rows".to_owned(), None, Some("30".to_owned())),
        ]
    );

    let rows = export_rows(&t.s.alpha, json!({ "supplier": t.bolt_works.id, "sort": "number" })).await?;
    assert_eq!(rows.len(), 31, "every page, not the page shown");

    Ok(())
}

#[laravel::test]
async fn describe_names_each_sort_and_grouping(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "5").await?;
    for (sort, words) in [
        ("number", "Number (A–Z)"),
        ("-number", "Number (Z–A)"),
        ("created", "Created (oldest first)"),
        ("-created", "Created (newest first)"),
        ("expected", "Expected date (earliest first)"),
        ("-expected", "Expected date (latest first)"),
        ("total", "Total (low–high)"),
        ("-total", "Total (high–low)"),
    ] {
        assert_eq!(
            purchase_order_list::describe(&t.s.alpha, &query(json!({ "sort": sort }))).await?,
            format!("sorted by {words}")
        );
    }
    assert_eq!(
        purchase_order_list::describe(
            &t.s.alpha,
            &query(json!({
                "search": "PO26",
                "state": "approved",
                "supplier": t.acme.id,
                "product": t.bolt.id,
                "to_approve": "1",
                "group_by": "state",
                "sort": "-total",
                "per_page": 25,
            }))
        )
        .await?,
        "Search \"PO26\"; State Approved; Supplier Acme Supply; Product [BOLT-M8] Hex bolt M8; To approve; grouped by State; \
         sorted by Total (high–low)"
    );

    Ok(())
}

#[laravel::test]
async fn describe_names_only_suppliers_of_this_companys_pos(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "5").await?;
    order(&t.s.beta, &t.beta_only, &t.s.beta_user, &t.beta_part, "5").await?;
    let private_customer = customer(&t.s.alpha, "Private Customer").await?;
    let idle_supplier = supplier(&t.s.alpha, "Idle Supplier").await?;

    for partner in [&private_customer, &idle_supplier, &t.beta_only] {
        assert_eq!(
            purchase_order_list::describe(&t.s.alpha, &query(json!({ "supplier": partner.id }))).await?,
            format!("Supplier #{}", partner.id),
            "{} supplies none of Alpha's POs",
            partner.name
        );
    }

    // The export's history entry, through the Export button.
    export_request(
        &app,
        &t.s.alpha_user,
        &format!("/alpha/purchase-orders/export?supplier={}", private_customer.id),
    )
    .await
    .assert_ok();
    let entries = exported_entries().await?;
    let filters = entries
        .last()
        .expect("a data.exported entry")
        .changes
        .0
        .iter()
        .find(|change| change.field == "Filters")
        .and_then(|change| change.new.clone());
    assert_eq!(filters, Some(format!("Supplier #{}", private_customer.id)));

    Ok(())
}

#[laravel::test]
async fn a_removed_creator_reads_removed_user_in_the_export(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mut orphan = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "5").await?;
    app::audit::transaction(async || {
        update!(orphan { created_by: None }).await?;
        Ok(())
    })
    .await?;

    let rows = export_rows(&t.s.alpha, json!({})).await?;
    assert_eq!(rows[1][6], Data::String("Removed user".into()));
    let props = props(&app, &t.s.alpha_user, "/alpha/purchase-orders").await;
    assert!(props["purchaseOrders"]["data"][0]["createdBy"].is_null());

    Ok(())
}

#[laravel::test]
async fn the_eleventh_export_in_a_minute_gets_429_and_writes_nothing(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.bolt, "1").await?;
    let other = member_in(&t.s.alpha, "Oli Other", "oli@other.test", &["purchase_manager"]).await?;
    let file = "/alpha/purchase-orders/export";
    app.freeze_time();

    for _ in 0..10 {
        export_request(&app, &t.s.alpha_user, file).await.assert_ok();
    }
    export_request(&app, &t.s.alpha_user, file).await.assert_status(429);
    assert_eq!(exported_entries().await?.len(), 10);
    // The list itself isn't limited, and other people aren't held up.
    props(&app, &t.s.alpha_user, "/alpha/purchase-orders").await;
    export_request(&app, &other, file).await.assert_ok();

    app.travel(1.minutes());
    export_request(&app, &t.s.alpha_user, file).await.assert_ok();
    assert_eq!(exported_entries().await?.len(), 12);

    Ok(())
}

// --- The PO page's arrows ------------------------------------------------------------------

async fn neighbours(app: &Application, user: &User, url: &str) -> Value {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    page.missing("neighbours").deferred("neighbours", &["neighbours"]);
    let page = page.load_deferred_props().await;
    page.prop("neighbours").cloned().expect("a neighbours prop")
}

#[laravel::test]
async fn the_po_pages_arrows_follow_the_lists_order_for_the_same_filters(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    app.freeze_time();
    let mut all = Vec::new();
    for (n, price) in ["5", "5", "1", "9", "5", "3"].into_iter().enumerate() {
        let supplier = if n % 2 == 0 { &t.acme } else { &t.bolt_works };
        all.push(order(&t.s.alpha, supplier, &t.s.alpha_user, &t.bolt, price).await?);
    }
    set_expected(&all[1], "2027-02-01").await?;
    set_expected(&all[4], "2027-01-01").await?;
    let hidden = order(&t.s.alpha, &t.acme, &t.s.alpha_user, &t.nut, "4").await?;
    let user = &t.s.alpha_user;

    let by_product = format!("product={}&sort=-total", t.bolt.id);
    for filters in [
        "",
        "sort=-total",
        "sort=expected",
        "sort=-expected",
        "group_by=supplier&sort=total",
        "group_by=state&sort=number",
        by_product.as_str(),
        "search=acme&sort=created",
    ] {
        let rows = props(&app, user, &format!("/alpha/purchase-orders?{filters}")).await;
        let ids = ids_of(&rows["purchaseOrders"]["data"]);
        assert!(ids.len() >= 3, "{filters}: {ids:?}");
        for (index, id) in ids.iter().enumerate() {
            let found = neighbours(&app, user, &format!("/alpha/purchase-orders/{id}?{filters}")).await;
            assert_eq!(
                found,
                json!({
                    "position": index + 1,
                    "total": ids.len(),
                    "previousId": index.checked_sub(1).map(|before| ids[before]),
                    "nextId": ids.get(index + 1),
                    "page": 1,
                }),
                "{filters}, row {index}"
            );
        }
    }

    // A PO the filters leave out has no arrows.
    let url = format!("/alpha/purchase-orders/{}?product={}", hidden.id, t.bolt.id);
    assert_eq!(neighbours(&app, user, &url).await, Value::Null);
    // The page number follows per_page.
    let rows = props(&app, user, "/alpha/purchase-orders?per_page=25").await;
    let last = *ids_of(&rows["purchaseOrders"]["data"]).last().expect("rows");
    assert_eq!(
        neighbours(&app, user, &format!("/alpha/purchase-orders/{last}?per_page=25")).await["page"],
        1
    );

    Ok(())
}
