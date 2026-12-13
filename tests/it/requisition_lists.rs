//! Sprint 17 slice A4: the Requisitions list, its filters, Group by, arrows and export.

use crate::support::{
    TwoCompanies, assert_cannot_reach, member_in, override_access, po_line, product, purchase_order, put_in_groups,
    read_sheet, req_line, requisition, supplier, two_companies,
};
use app::access::Permission;
use app::approvals;
use app::audit;
use app::export;
use app::http::handlers::requisition_exports;
use app::models::{AuditLog, Company, Partner, Product, Requisition, RequisitionState, User};
use app::requisition_list::{self, RequisitionListQuery};
use calamine::Data;
use laravel::db::Json;
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

/// Alpha and Beta. In Alpha: Pat (Purchase: Manager: sees suppliers and POs, exports, approves),
/// Ivy (Inventory: User: views requisitions, no export, no suppliers), Iris (Inventory: Manager:
/// exports, sees POs, no suppliers). Beta's member is a Purchase: Manager there. Acme Supply,
/// a Hex bolt M8 and a Hex nut M8.
struct Setup {
    s: TwoCompanies,
    pat: User,
    ivy: User,
    iris: User,
    acme: Partner,
    bolt: Product,
    nut: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let pat = member_in(&s.alpha, "Pat Purchase", "pat@purchase.test", &["purchase_manager"]).await?;
    let ivy = member_in(&s.alpha, "Ivy Inventory", "ivy@inventory.test", &["inventory_user"]).await?;
    let iris = member_in(
        &s.alpha,
        "Iris Inventory",
        "iris@inventory.test",
        &["inventory_manager"],
    )
    .await?;
    put_in_groups(&s.beta, &s.beta_user, &["purchase_manager"]).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    Ok(Setup {
        s,
        pat,
        ivy,
        iris,
        acme,
        bolt,
        nut,
    })
}

fn date(text: &str) -> Date {
    text.parse().expect("a date")
}

/// Moves the requisition to `state` with this needed-by date and purpose, straight on the row,
/// with the step's timestamps the table's checks need.
async fn set(
    requisition: &mut Requisition,
    state: RequisitionState,
    needed_by: Option<&str>,
    reason: Option<&str>,
) -> laravel::Result<()> {
    audit::transaction(async || {
        let now = Some(laravel::now().timestamp());
        update!(requisition {
            state: state,
            needed_by: needed_by.map(date),
            reason: reason.map(str::to_owned),
            approved_at: matches!(state, RequisitionState::Approved | RequisitionState::Ordered)
                .then_some(now)
                .flatten(),
            ordered_at: (state == RequisitionState::Ordered).then_some(now).flatten(),
            cancelled_at: (state == RequisitionState::Cancelled).then_some(now).flatten(),
        })
        .await
    })
    .await
}

async fn page(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let mut props = json!({});
    for key in [
        "requisitions",
        "groups",
        "filters",
        "states",
        "productFilter",
        "canCreate",
    ] {
        props[key] = page.prop(key).cloned().unwrap_or(Value::Null);
    }
    props
}

fn numbers(props: &Value) -> Vec<String> {
    props["requisitions"]["data"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|row| row["number"].as_str().unwrap_or_default().to_owned())
        .collect()
}

async fn listed(app: &Application, user: &User, url: &str) -> Vec<String> {
    numbers(&page(app, user, url).await)
}

fn query(value: Value) -> RequisitionListQuery {
    serde_json::from_value(value).expect("list query")
}

/// The export's rows in `company`, header first.
async fn export_rows(company: &Company, value: Value, sees_orders: bool) -> laravel::Result<Vec<Vec<Data>>> {
    let sheet = requisition_exports::sheet(company, &query(value), None, sees_orders).await?;
    let bytes = export::workbook(&sheet, &export::timezone(company))?;
    Ok(read_sheet(&bytes))
}

fn texts(row: &[Data]) -> Vec<String> {
    row.iter().map(ToString::to_string).collect()
}

// --- The list ------------------------------------------------------------------------------

#[laravel::test]
async fn the_list_shows_this_companys_requisitions_newest_first(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mia = &t.s.alpha_user;
    let first = requisition(&t.s.alpha, mia, vec![req_line(&t.bolt, "5"), req_line(&t.nut, "2")]).await?;
    let mut second = requisition(&t.s.alpha, &t.pat, vec![req_line(&t.nut, "1")]).await?;
    set(
        &mut second,
        RequisitionState::Approved,
        Some("2026-12-20"),
        Some("Shelf restock"),
    )
    .await?;
    requisition(&t.s.beta, &t.s.beta_user, vec![req_line(&t.bolt, "9")]).await?;

    let props = page(&app, &t.pat, "/alpha/requisitions").await;
    let rows = &props["requisitions"]["data"];
    assert_eq!(numbers(&props), ["REQ2600002", "REQ2600001"]);
    assert_eq!(rows[0]["id"], second.id);
    assert_eq!(rows[0]["state"], "approved");
    assert_eq!(rows[0]["neededBy"], "2026-12-20");
    assert_eq!(rows[0]["reason"], "Shelf restock");
    assert_eq!(rows[0]["lines"], 1);
    assert_eq!(rows[0]["createdBy"], "Pat Purchase");
    assert_eq!(rows[0]["purchaseOrders"], json!([]));
    assert!(rows[0]["groupKey"].is_null(), "no group key when not grouped");
    assert_eq!(rows[1]["id"], first.id);
    assert_eq!(rows[1]["state"], "draft");
    assert!(rows[1]["neededBy"].is_null());
    assert_eq!(rows[1]["lines"], 2);
    assert_eq!(rows[1]["createdBy"], "Mia Member");
    assert_eq!(props["requisitions"]["total"], 2);
    assert_eq!(props["canCreate"], true);
    assert_eq!(props["states"].as_array().map(Vec::len), Some(5));
    assert_eq!(
        props["states"][1],
        json!({ "value": "to_approve", "label": "To approve" })
    );
    // The page links are relative to the company.
    assert!(
        props["requisitions"]["first_page_url"]
            .as_str()
            .is_some_and(|url| url.starts_with("/alpha/requisitions")),
        "{}",
        props["requisitions"]["first_page_url"]
    );
    Ok(())
}

#[laravel::test]
async fn the_purchase_orders_column_comes_only_with_purchase_orders_view(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mut ordered = requisition(&t.s.alpha, &t.pat, vec![req_line(&t.bolt, "5").from(&t.acme)]).await?;
    set(&mut ordered, RequisitionState::Ordered, None, None).await?;
    let mut orders = Vec::new();
    for _ in 0..2 {
        let mut order = purchase_order(&t.s.alpha, &t.acme, &t.pat, vec![po_line(&t.bolt, "5", "1")]).await?;
        audit::transaction(async || {
            update!(order {
                requisition_id: Some(ordered.id)
            })
            .await
        })
        .await?;
        orders.push(order);
    }

    let props = page(&app, &t.pat, "/alpha/requisitions").await;
    assert_eq!(
        props["requisitions"]["data"][0]["purchaseOrders"],
        json!([
            { "id": orders[0].id, "number": orders[0].number },
            { "id": orders[1].id, "number": orders[1].number },
        ])
    );
    // The export's column joins the numbers.
    let rows = export_rows(&t.s.alpha, json!({}), true).await?;
    assert_eq!(rows[0][5].to_string(), "Purchase orders");
    assert_eq!(
        rows[1][5].to_string(),
        format!("{}, {}", orders[0].number, orders[1].number)
    );

    // Without purchase-orders:view the key is absent, and the export has no such column.
    let blind = member_in(&t.s.alpha, "Bea Blind", "bea@blind.test", &["purchase_manager"]).await?;
    override_access(&t.s.alpha, &blind, &[(Permission::PurchaseOrdersView, false)]).await?;
    let props = page(&app, &blind, "/alpha/requisitions").await;
    let row = &props["requisitions"]["data"][0];
    assert_eq!(row["number"], ordered.number);
    assert!(
        row.get("purchaseOrders").is_none(),
        "no POs without purchase-orders:view: {row}"
    );
    let rows = export_rows(&t.s.alpha, json!({}), false).await?;
    assert_eq!(
        texts(&rows[0]),
        [
            "Number",
            "State",
            "Needed by",
            "Purpose",
            "Lines",
            "Created by",
            "Created (Asia/Manila)"
        ]
    );
    assert!(!format!("{rows:?}").contains(&orders[0].number));
    Ok(())
}

// --- Permissions and isolation -------------------------------------------------------------

#[laravel::test]
async fn the_list_page_and_export_need_requisitions_view(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let req = requisition(&t.s.alpha, &t.pat, vec![req_line(&t.bolt, "1")]).await?;
    // Sales managers may export, but see no requisitions.
    let sales = member_in(&t.s.alpha, "Sam Sales", "sam@sales.test", &["sales_manager"]).await?;
    app.get("/alpha/requisitions")
        .acting_as(&sales)
        .await
        .assert_forbidden();
    app.get("/alpha/requisitions/export")
        .acting_as(&sales)
        .header("accept", "application/json")
        .await
        .assert_forbidden();
    app.get(format!("/alpha/requisitions/{}", req.id))
        .acting_as(&sales)
        .await
        .assert_forbidden();

    // Inventory users see the list but may not export it, nor create from it without the right.
    app.get("/alpha/requisitions").acting_as(&t.ivy).await.assert_ok();
    app.get("/alpha/requisitions/export")
        .acting_as(&t.ivy)
        .header("accept", "application/json")
        .await
        .assert_forbidden();
    let viewer = member_in(&t.s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    let props = page(&app, &viewer, "/alpha/requisitions").await;
    assert_eq!(props["canCreate"], false);

    let exported = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .count()
        .await?;
    assert_eq!(exported, 0);
    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_cannot_reach_betas_list_export_or_page(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let betas = requisition(&t.s.beta, &t.s.beta_user, vec![req_line(&t.bolt, "1")]).await?;

    for url in [
        "/beta/requisitions".to_owned(),
        "/beta/requisitions/export".to_owned(),
        format!("/beta/requisitions/{}", betas.id),
        format!("/alpha/requisitions/{}", betas.id),
    ] {
        assert_cannot_reach(&app, &t.pat, &url).await;
    }
    Ok(())
}

#[laravel::test]
async fn alphas_list_and_export_never_show_betas_requisitions(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let alphas = requisition(&t.s.alpha, &t.pat, vec![req_line(&t.nut, "1")]).await?;
    let mut betas = requisition(&t.s.beta, &t.s.beta_user, vec![req_line(&t.bolt, "9")]).await?;
    set(
        &mut betas,
        RequisitionState::ToApprove,
        Some("2026-12-15"),
        Some("Beta only"),
    )
    .await?;
    // Both are REQ2600001: tell them apart by id.
    assert_eq!(alphas.number, betas.number);

    for url in [
        "/alpha/requisitions".to_owned(),
        format!("/alpha/requisitions?product={}", t.bolt.id),
        "/alpha/requisitions?state=to_approve".to_owned(),
        "/alpha/requisitions?to_approve=1".to_owned(),
        "/alpha/requisitions?from=2026-12-15&to=2026-12-15".to_owned(),
        "/alpha/requisitions?search=REQ".to_owned(),
        "/alpha/requisitions?group_by=state".to_owned(),
    ] {
        let props = page(&app, &t.pat, &url).await;
        let ids: Vec<i64> = props["requisitions"]["data"]
            .as_array()
            .expect("a list")
            .iter()
            .filter_map(|row| row["id"].as_i64())
            .collect();
        assert!(!ids.contains(&betas.id), "{url}: {ids:?}");
        if url.ends_with("group_by=state") {
            assert_eq!(
                props["groups"],
                json!([{ "key": "draft", "label": "Draft", "count": 1 }])
            );
        }
    }

    let rows = export_rows(&t.s.alpha, json!({}), true).await?;
    assert_eq!(rows.len(), 2);
    assert!(!format!("{rows:?}").contains("Beta only"));
    let rows = export_rows(&t.s.alpha, json!({ "product": t.bolt.id }), true).await?;
    assert_eq!(rows.len(), 1, "only the header");
    Ok(())
}

// --- Search, filters, Group by, sort -------------------------------------------------------

/// Four requisitions in Alpha: REQ2600001 draft (bolt, needed 2026-12-10), REQ2600002 to approve
/// (nut, needed 2026-12-20), REQ2600003 approved (bolt and nut, no date), REQ2600004 cancelled
/// (nut, needed 2026-12-31).
async fn four(t: &Setup) -> laravel::Result<Vec<Requisition>> {
    let mia = &t.s.alpha_user;
    let mut one = requisition(&t.s.alpha, mia, vec![req_line(&t.bolt, "1")]).await?;
    set(&mut one, RequisitionState::Draft, Some("2026-12-10"), None).await?;
    let mut two = requisition(&t.s.alpha, mia, vec![req_line(&t.nut, "1")]).await?;
    set(&mut two, RequisitionState::ToApprove, Some("2026-12-20"), None).await?;
    let mut three = requisition(&t.s.alpha, mia, vec![req_line(&t.bolt, "1"), req_line(&t.nut, "2")]).await?;
    set(&mut three, RequisitionState::Approved, None, None).await?;
    let mut four = requisition(&t.s.alpha, mia, vec![req_line(&t.nut, "3")]).await?;
    set(&mut four, RequisitionState::Cancelled, Some("2026-12-31"), None).await?;
    Ok(vec![one, two, three, four])
}

#[laravel::test]
async fn search_and_filters_narrow_the_list(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    four(&t).await?;
    let pat = &t.pat;

    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?search=00003").await,
        ["REQ2600003"]
    );
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?search=req26").await.len(),
        4,
        "the search ignores case"
    );
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?state=approved").await,
        ["REQ2600003"]
    );
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?to_approve=1").await,
        ["REQ2600002"]
    );
    // To approve with another state chosen too matches nothing.
    assert!(
        listed(&app, pat, "/alpha/requisitions?to_approve=1&state=draft")
            .await
            .is_empty()
    );
    assert_eq!(
        listed(&app, pat, &format!("/alpha/requisitions?product={}", t.bolt.id)).await,
        ["REQ2600003", "REQ2600001"]
    );
    // Needed by, both ends inclusive; a requisition without a date never matches a range.
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?from=2026-12-20").await,
        ["REQ2600004", "REQ2600002"]
    );
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?to=2026-12-20").await,
        ["REQ2600002", "REQ2600001"]
    );
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?from=2026-12-11&to=2026-12-30").await,
        ["REQ2600002"]
    );

    // The product filter's chip names the product.
    let props = page(&app, pat, &format!("/alpha/requisitions?product={}", t.nut.id)).await;
    assert_eq!(
        props["productFilter"],
        json!({ "value": t.nut.id.to_string(), "label": "[NUT-M8] Hex nut M8" })
    );
    Ok(())
}

#[laravel::test]
async fn waiting_for_me_shows_nothing_without_an_open_request(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    four(&t).await?;

    // Nothing has been asked through the approval engine yet (slice A3): nothing waits for anyone.
    assert!(
        listed(&app, &t.pat, "/alpha/requisitions?waiting_for_me=1")
            .await
            .is_empty()
    );
    assert!(
        listed(&app, &t.ivy, "/alpha/requisitions?waiting_for_me=1")
            .await
            .is_empty()
    );
    Ok(())
}

#[laravel::test]
async fn waiting_for_me_shows_what_each_approver_could_decide_now(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let pat = &t.pat;
    // Rae asks for stock but can't approve; Otto and Eve approve, but not their own requisitions.
    let rae = member_in(&t.s.alpha, "Rae Requester", "rae@requester.test", &["purchase_user"]).await?;
    let otto = member_in(&t.s.alpha, "Otto Approver", "otto@approver.test", &["purchase_manager"]).await?;
    let eve = member_in(&t.s.alpha, "Eve Editor", "eve@editor.test", &["purchase_manager"]).await?;
    for approver in [&otto, &eve] {
        override_access(&t.s.alpha, approver, &[(Permission::RequisitionsApproveOwn, false)]).await?;
    }
    // REQ2600001: Rae's own. REQ2600002: Otto's own. REQ2600003: Rae's, with Eve among its
    // editors. REQ2600004: Rae's draft, never sent.
    let raes = requisition(&t.s.alpha, &rae, vec![req_line(&t.bolt, "1")]).await?;
    let ottos = requisition(&t.s.alpha, &otto, vec![req_line(&t.bolt, "2")]).await?;
    let mut edited = requisition(&t.s.alpha, &rae, vec![req_line(&t.nut, "3")]).await?;
    audit::transaction(async || {
        update!(edited {
            editor_ids: Json(vec![rae.id, eve.id])
        })
        .await
    })
    .await?;
    requisition(&t.s.alpha, &rae, vec![req_line(&t.nut, "4")]).await?;
    for (requester, req) in [(&rae, &raes), (&otto, &ottos), (&rae, &edited)] {
        let submitted =
            approvals::submit::<Requisition>(requester, &t.s.alpha, req.id, approvals::Request::default()).await?;
        assert!(
            matches!(submitted, approvals::Submitted::Requested { .. }),
            "{} waits for an approver",
            req.number
        );
    }

    let waiting = "/alpha/requisitions?waiting_for_me=1";
    // Pat holds approve-own: everything waiting, his or not.
    assert_eq!(
        listed(&app, pat, waiting).await,
        ["REQ2600003", "REQ2600002", "REQ2600001"]
    );
    // Otto never sees his own; Eve never sees the one she edited.
    assert_eq!(listed(&app, &otto, waiting).await, ["REQ2600003", "REQ2600001"]);
    assert_eq!(listed(&app, &eve, waiting).await, ["REQ2600002", "REQ2600001"]);
    // Without requisitions:approve nothing waits for you, even what you asked for.
    assert!(listed(&app, &rae, waiting).await.is_empty());
    assert!(listed(&app, &t.ivy, waiting).await.is_empty());
    // Without the filter, all four show.
    assert_eq!(listed(&app, &otto, "/alpha/requisitions").await.len(), 4);

    // The export reads the same filter for the one exporting.
    let filters = query(json!({ "waiting_for_me": "1" }));
    for (user, expected) in [
        (&otto, vec!["REQ2600003", "REQ2600001"]),
        (&eve, vec!["REQ2600002", "REQ2600001"]),
        (&rae, vec![]),
    ] {
        let condition = requisition_list::waiting_for_me(user, &t.s.alpha, &filters).await?;
        let sheet = requisition_exports::sheet(&t.s.alpha, &filters, condition, true).await?;
        let rows = read_sheet(&export::workbook(&sheet, &export::timezone(&t.s.alpha))?);
        let numbers: Vec<String> = rows[1..].iter().map(|row| row[0].to_string()).collect();
        assert_eq!(numbers, expected, "{}", user.name);
    }
    app.get("/alpha/requisitions/export?waiting_for_me=1")
        .acting_as(&otto)
        .header("accept", "application/json")
        .await
        .assert_ok();
    let entry = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .first()
        .await?
        .expect("an export entry");
    let rows_logged = entry
        .changes
        .0
        .iter()
        .find(|change| change.field == "Rows")
        .and_then(|change| change.new.clone());
    assert_eq!(rows_logged.as_deref(), Some("2"));
    Ok(())
}

#[laravel::test]
async fn group_by_state_counts_every_page_in_workflow_order(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    four(&t).await?;
    for _ in 0..25 {
        requisition(&t.s.alpha, &t.pat, vec![req_line(&t.bolt, "1")]).await?;
    }

    // 26 drafts, then one each of the others: page 1 of 25 holds only drafts.
    let props = page(&app, &t.pat, "/alpha/requisitions?group_by=state&per_page=25").await;
    assert_eq!(
        props["groups"],
        json!([{ "key": "draft", "label": "Draft", "count": 26 }])
    );
    let rows = props["requisitions"]["data"].as_array().expect("a list");
    assert_eq!(rows.len(), 25);
    assert!(rows.iter().all(|row| row["groupKey"] == "draft"));

    let props = page(&app, &t.pat, "/alpha/requisitions?group_by=state&per_page=25&page=2").await;
    assert_eq!(
        props["groups"],
        json!([
            { "key": "draft", "label": "Draft", "count": 26 },
            { "key": "to_approve", "label": "To approve", "count": 1 },
            { "key": "approved", "label": "Approved", "count": 1 },
            { "key": "cancelled", "label": "Cancelled", "count": 1 },
        ])
    );
    assert_eq!(numbers(&props)[1..], ["REQ2600002", "REQ2600003", "REQ2600004"]);
    Ok(())
}

#[laravel::test]
async fn sorting_by_number_needed_by_and_created(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    four(&t).await?;
    let pat = &t.pat;

    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?sort=number").await,
        ["REQ2600001", "REQ2600002", "REQ2600003", "REQ2600004"]
    );
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?sort=-number").await,
        ["REQ2600004", "REQ2600003", "REQ2600002", "REQ2600001"]
    );
    // Without a date last, either way.
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?sort=needed").await,
        ["REQ2600001", "REQ2600002", "REQ2600004", "REQ2600003"]
    );
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?sort=-needed").await,
        ["REQ2600004", "REQ2600002", "REQ2600001", "REQ2600003"]
    );
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?sort=created").await,
        ["REQ2600001", "REQ2600002", "REQ2600003", "REQ2600004"]
    );
    // An unknown sort falls back to newest first.
    assert_eq!(
        listed(&app, pat, "/alpha/requisitions?sort=reason").await,
        ["REQ2600004", "REQ2600003", "REQ2600002", "REQ2600001"]
    );
    Ok(())
}

// --- Export ----------------------------------------------------------------------------------

#[laravel::test]
async fn the_export_has_the_lists_columns_and_no_supplier(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mut req = requisition(
        &t.s.alpha,
        &t.pat,
        vec![req_line(&t.bolt, "5").from(&t.acme), req_line(&t.nut, "2")],
    )
    .await?;
    set(
        &mut req,
        RequisitionState::Approved,
        Some("2026-12-20"),
        Some("Shelf restock"),
    )
    .await?;

    let rows = export_rows(&t.s.alpha, json!({}), true).await?;
    assert_eq!(
        texts(&rows[0]),
        [
            "Number",
            "State",
            "Needed by",
            "Purpose",
            "Lines",
            "Purchase orders",
            "Created by",
            "Created (Asia/Manila)"
        ]
    );
    assert_eq!(
        texts(&rows[1])[..7],
        [
            "REQ2600001",
            "Approved",
            "2026-12-20",
            "Shelf restock",
            "2",
            "",
            "Pat Purchase"
        ]
    );
    // The lines' suppliers never show, whoever exports.
    assert!(!format!("{rows:?}").contains("Acme Supply"));
    Ok(())
}

#[laravel::test]
async fn exporting_downloads_the_file_and_writes_data_exported(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    four(&t).await?;

    let url = format!(
        "/alpha/requisitions/export?search=req&state=to_approve&product={}&from=2026-12-01&to=2026-12-31&to_approve=1&group_by=state&sort=-needed&page=2",
        t.nut.id
    );
    // Iris exports without suppliers:view.
    app.get(&url)
        .acting_as(&t.iris)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_header("cache-control", "no-store")
        .assert_header_contains("content-type", "spreadsheetml")
        .assert_header_contains("content-disposition", "requisitions-alpha-");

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
            ("List".to_owned(), Some("Requisitions".to_owned())),
            (
                "Filters".to_owned(),
                Some(
                    "Search \"req\"; State To approve; Product [NUT-M8] Hex nut M8; Needed from 2026-12-01; \
                     Needed until 2026-12-31; To approve; grouped by State; sorted by Needed by (latest first)"
                        .to_owned()
                )
            ),
            ("Rows".to_owned(), Some("1".to_owned())),
        ]
    );

    // Not from the Export button: a plain link from another site.
    app.get("/alpha/requisitions/export")
        .acting_as(&t.pat)
        .header("sec-fetch-site", "cross-site")
        .await
        .assert_forbidden();
    Ok(())
}

#[laravel::test]
async fn describe_names_no_filters(_app: Application) -> laravel::Result<()> {
    assert_eq!(requisition_list::describe(&query(json!({}))).await?, "No filters");
    assert_eq!(
        requisition_list::describe(&query(json!({ "product": 999_999, "waiting_for_me": "1" }))).await?,
        "Product #999999; Waiting for me"
    );
    Ok(())
}

// --- Arrows on the requisition page --------------------------------------------------------

async fn neighbours(app: &Application, user: &User, url: &str) -> Value {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    page.missing("neighbours").deferred("neighbours", &["neighbours"]);
    let page = page.load_deferred_props().await;
    page.prop("neighbours").cloned().expect("a neighbours prop")
}

#[laravel::test]
async fn the_requisition_pages_arrows_follow_the_lists_filters(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let reqs = four(&t).await?;
    let pat = &t.pat;
    let url = |index: usize, query: &str| format!("/alpha/requisitions/{}{query}", reqs[index].id);

    // The default list: newest first.
    assert_eq!(
        neighbours(&app, pat, &url(1, "")).await,
        json!({ "position": 3, "total": 4, "previousId": reqs[2].id, "nextId": reqs[0].id, "page": 1 })
    );
    // The nut's requisitions by number.
    let query = format!("?product={}&sort=number", t.nut.id);
    assert_eq!(
        neighbours(&app, pat, &url(1, &query)).await,
        json!({ "position": 1, "total": 3, "previousId": null, "nextId": reqs[2].id, "page": 1 })
    );
    assert_eq!(
        neighbours(&app, pat, &url(3, &query)).await,
        json!({ "position": 3, "total": 3, "previousId": reqs[2].id, "nextId": null, "page": 1 })
    );
    // Not in the filtered list: no arrows.
    assert_eq!(neighbours(&app, pat, &url(0, &query)).await, Value::Null);
    Ok(())
}

#[laravel::test]
async fn the_arrows_name_the_list_page_holding_the_requisition(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mut all = Vec::new();
    for _ in 0..26 {
        all.push(requisition(&t.s.alpha, &t.pat, vec![req_line(&t.bolt, "1")]).await?);
    }
    let pat = &t.pat;

    // By number with 25 a page, the 26th requisition sits on page 2, the 25th on page 1.
    let last = neighbours(
        &app,
        pat,
        &format!("/alpha/requisitions/{}?sort=number&per_page=25", all[25].id),
    )
    .await;
    assert_eq!(
        last,
        json!({ "position": 26, "total": 26, "previousId": all[24].id, "nextId": null, "page": 2 })
    );
    let twenty_fifth = neighbours(
        &app,
        pat,
        &format!("/alpha/requisitions/{}?sort=number&per_page=25", all[24].id),
    )
    .await;
    assert_eq!(twenty_fifth["page"], 1);
    Ok(())
}
