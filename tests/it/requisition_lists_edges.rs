//! Sprint 17 slice A4, edges: the Requisitions list's isolation under every filter, permissions
//! one user per case, Group by counts with filters, wildcard searches, sort stability, page sizes,
//! the 10,000-row export limit and the requisition page's arrows at the ends.

use crate::support::{
    TwoCompanies, assert_cannot_reach, member_in, override_access, product, put_in_groups, req_line, requisition,
    two_companies,
};
use app::access::Permission;
use app::approvals;
use app::audit;
use app::export::{self, MAX_ROWS};
use app::http::handlers::requisition_exports;
use app::models::{AuditLog, Company, Product, Requisition, RequisitionState, User};
use app::requisition_list::{self, RequisitionListQuery};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

struct Setup {
    s: TwoCompanies,
    /// Alpha: Purchase: Manager (approves, approve-own, exports, sees POs).
    pat: User,
    bolt: Product,
    nut: Product,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let pat = member_in(&s.alpha, "Pat Purchase", "pat@edges.test", &["purchase_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["purchase_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    Ok(Setup { s, pat, bolt, nut })
}

fn date(text: &str) -> Date {
    text.parse().expect("a date")
}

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

/// REQ2600001 draft (bolt, 2026-12-10), REQ2600002 to approve (nut, 2026-12-20), REQ2600003
/// approved (bolt and nut, no date), REQ2600004 cancelled (nut, 2026-12-31), all by Mia.
async fn four(t: &Setup) -> laravel::Result<Vec<Requisition>> {
    let mia = &t.s.alpha_user;
    let mut one = requisition(&t.s.alpha, mia, vec![req_line(&t.bolt, "1")]).await?;
    set(&mut one, RequisitionState::Draft, Some("2026-12-10"), Some("Alpha one")).await?;
    let mut two = requisition(&t.s.alpha, mia, vec![req_line(&t.nut, "1")]).await?;
    set(
        &mut two,
        RequisitionState::ToApprove,
        Some("2026-12-20"),
        Some("Alpha two"),
    )
    .await?;
    let mut three = requisition(&t.s.alpha, mia, vec![req_line(&t.bolt, "1"), req_line(&t.nut, "2")]).await?;
    set(&mut three, RequisitionState::Approved, None, Some("Alpha three")).await?;
    let mut four = requisition(&t.s.alpha, mia, vec![req_line(&t.nut, "3")]).await?;
    set(
        &mut four,
        RequisitionState::Cancelled,
        Some("2026-12-31"),
        Some("Alpha four"),
    )
    .await?;
    Ok(vec![one, two, three, four])
}

/// Beta's mirror of [`four`], every one marked "Beta only" in its purpose, with the same numbers.
async fn betas_four(t: &Setup) -> laravel::Result<Vec<Requisition>> {
    let bea = &t.s.beta_user;
    let mut out = Vec::new();
    for (state, needed, lines) in [
        (
            RequisitionState::Draft,
            Some("2026-12-10"),
            vec![req_line(&t.bolt, "1")],
        ),
        (
            RequisitionState::ToApprove,
            Some("2026-12-20"),
            vec![req_line(&t.nut, "1")],
        ),
        (
            RequisitionState::Approved,
            None,
            vec![req_line(&t.bolt, "1"), req_line(&t.nut, "1")],
        ),
        (
            RequisitionState::Cancelled,
            Some("2026-12-31"),
            vec![req_line(&t.nut, "1")],
        ),
    ] {
        let mut req = requisition(&t.s.beta, bea, lines).await?;
        set(&mut req, state, needed, Some("Beta only")).await?;
        out.push(req);
    }
    Ok(out)
}

async fn props(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let mut props = json!({});
    for key in ["requisitions", "groups", "filters", "canCreate"] {
        props[key] = page.prop(key).cloned().unwrap_or(Value::Null);
    }
    props
}

fn ids(props: &Value) -> Vec<i64> {
    props["requisitions"]["data"]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|row| row["id"].as_i64())
        .collect()
}

fn numbers(props: &Value) -> Vec<String> {
    props["requisitions"]["data"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|row| row["number"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn query(value: Value) -> RequisitionListQuery {
    serde_json::from_value(value).expect("list query")
}

async fn export_text(company: &Company, filters: Value, waiting: Option<db::Condition>) -> laravel::Result<String> {
    let sheet = requisition_exports::sheet(company, &query(filters), waiting, true).await?;
    Ok(format!("{:?}", sheet.rows))
}

async fn export_entries() -> laravel::Result<u64> {
    AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .count()
        .await
}

async fn export_request(app: &Application, user: &User, url: &str) -> TestResponse {
    app.get(url).acting_as(user).header("accept", "application/json").await
}

async fn neighbours(app: &Application, user: &User, url: &str) -> Value {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    let page = page.load_deferred_props().await;
    page.prop("neighbours").cloned().unwrap_or(Value::Null)
}

/// `count` draft requisitions in `company` written in one statement, numbered `{prefix}{n}`, all
/// created at the same instant (the factory path would take minutes for thousands).
async fn bulk(company: &Company, prefix: &str, count: i64) -> laravel::Result<()> {
    let company_id = company.id;
    db::query!(
        "insert into requisitions (company_id, number, state, created_at, updated_at) \
         select {company_id}, {prefix} || lpad(n::text, 6, '0'), 'draft', \
         timestamp '2026-12-01 00:00:00', timestamp '2026-12-01 00:00:00' \
         from generate_series(1, {count}) as n"
    )
    .statement()
    .await?;
    Ok(())
}

// --- Isolation under every filter ----------------------------------------------------------------

#[laravel::test]
async fn every_filter_and_its_export_keeps_to_this_company(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    four(&t).await?;
    let betas = betas_four(&t).await?;
    let beta_ids: Vec<i64> = betas.iter().map(|req| req.id).collect();

    let filters = [
        json!({}),
        json!({ "search": "REQ2600001" }),
        json!({ "state": "approved" }),
        json!({ "state": "cancelled" }),
        json!({ "product": t.bolt.id }),
        json!({ "product": t.nut.id }),
        json!({ "from": "2026-12-01" }),
        json!({ "to": "2026-12-31" }),
        json!({ "from": "2026-12-20", "to": "2026-12-20" }),
        json!({ "to_approve": "1" }),
        json!({ "group_by": "state" }),
        json!({ "sort": "needed" }),
        json!({ "sort": "-number", "group_by": "state", "product": t.nut.id }),
    ];
    for filter in &filters {
        let pairs: Vec<String> = filter
            .as_object()
            .expect("an object")
            .iter()
            .map(|(key, value)| match value {
                Value::String(text) => format!("{key}={text}"),
                other => format!("{key}={other}"),
            })
            .collect();
        let url = format!("/alpha/requisitions?{}", pairs.join("&"));
        let listed = ids(&props(&app, &t.pat, &url).await);
        assert!(listed.iter().all(|id| !beta_ids.contains(id)), "{url}: {listed:?}");
        let exported = export_text(&t.s.alpha, filter.clone(), None).await?;
        assert!(!exported.contains("Beta only"), "{filter}: {exported}");
    }
    // Over HTTP too, with every filter at once.
    let before = export_entries().await?;
    export_request(
        &app,
        &t.pat,
        &format!(
            "/alpha/requisitions/export?search=REQ&state=to_approve&product={}&from=2026-12-01&to=2026-12-31&to_approve=1&group_by=state",
            t.nut.id
        ),
    )
    .await
    .assert_ok();
    let entry = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .order_by(AuditLog::id.desc())
        .first()
        .await?
        .expect("an export entry");
    assert_eq!(export_entries().await?, before + 1);
    assert_eq!(entry.company_id, Some(t.s.alpha.id));
    let rows = entry
        .changes
        .0
        .iter()
        .find(|change| change.field == "Rows")
        .and_then(|change| change.new.clone());
    assert_eq!(rows.as_deref(), Some("1"), "only Alpha's REQ2600002");
    Ok(())
}

#[laravel::test]
async fn waiting_for_me_never_shows_another_companys_requests(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    // Ava approves in both companies; Rae and Rob ask in Alpha and Beta.
    let ava = member_in(&t.s.alpha, "Ava Approver", "ava@edges.test", &["purchase_manager"]).await?;
    crate::support::join(&t.s.beta, &ava).await?;
    put_in_groups(&t.s.beta, &ava, &["purchase_manager"]).await?;
    let rae = member_in(&t.s.alpha, "Rae Requester", "rae@edges.test", &["purchase_user"]).await?;
    let rob = member_in(&t.s.beta, "Rob Requester", "rob@edges.test", &["purchase_user"]).await?;
    let alphas = requisition(&t.s.alpha, &rae, vec![req_line(&t.bolt, "1")]).await?;
    let betas = requisition(&t.s.beta, &rob, vec![req_line(&t.bolt, "1")]).await?;
    approvals::submit::<Requisition>(&rae, &t.s.alpha, alphas.id, approvals::Request::default()).await?;
    approvals::submit::<Requisition>(&rob, &t.s.beta, betas.id, approvals::Request::default()).await?;

    let in_alpha = props(&app, &ava, "/alpha/requisitions?waiting_for_me=1").await;
    assert_eq!(ids(&in_alpha), [alphas.id]);
    let ava_again = User::query().filter(User::id.eq(ava.id)).first_or_fail().await?;
    let in_beta = props(&app, &ava_again, "/beta/requisitions?waiting_for_me=1").await;
    assert_eq!(ids(&in_beta), [betas.id]);

    let filters = query(json!({ "waiting_for_me": "1" }));
    let condition = requisition_list::waiting_for_me(&ava, &t.s.alpha, &filters).await?;
    let sheet = requisition_exports::sheet(&t.s.alpha, &filters, condition, true).await?;
    assert_eq!(sheet.rows.len(), 1);
    // Beta's condition used on Alpha's list still finds only Alpha's rows.
    let betas_condition = requisition_list::waiting_for_me(&ava, &t.s.beta, &filters).await?;
    let sheet = requisition_exports::sheet(&t.s.alpha, &filters, betas_condition, true).await?;
    assert!(sheet.rows.is_empty(), "{:?}", sheet.rows);
    Ok(())
}

#[laravel::test]
async fn the_arrows_never_lead_to_another_companys_requisition(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let alphas = four(&t).await?;
    let betas = betas_four(&t).await?;
    let beta_ids: Vec<i64> = betas.iter().map(|req| req.id).collect();
    for req in &alphas {
        let arrows = neighbours(&app, &t.pat, &format!("/alpha/requisitions/{}", req.id)).await;
        assert_eq!(arrows["total"], 4);
        for key in ["previousId", "nextId"] {
            if let Some(id) = arrows[key].as_i64() {
                assert!(!beta_ids.contains(&id), "{key} {id}");
            }
        }
    }
    // Beta's requisition under Alpha's code, whatever the query says.
    assert_cannot_reach(
        &app,
        &t.pat,
        &format!("/alpha/requisitions/{}?sort=number", betas[0].id),
    )
    .await;
    Ok(())
}

// --- Permissions, one user per case --------------------------------------------------------------

#[laravel::test]
async fn each_permission_case_on_the_list_and_export(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let req = requisition(&t.s.alpha, &t.pat, vec![req_line(&t.bolt, "1")]).await?;
    let list = "/alpha/requisitions";
    let file = "/alpha/requisitions/export";

    // Not a member: nothing.
    let stranger = member_in(&t.s.beta, "Sol Stranger", "sol@edges.test", &["purchase_manager"]).await?;
    assert_cannot_reach(&app, &stranger, list).await;
    let stranger2 = User::query().filter(User::id.eq(stranger.id)).first_or_fail().await?;
    assert_cannot_reach(&app, &stranger2, file).await;

    // A member with no groups: 403 on all three.
    let bare = member_in(&t.s.alpha, "Ben Bare", "ben@edges.test", &[]).await?;
    app.get(list).acting_as(&bare).await.assert_forbidden();
    let bare2 = User::query().filter(User::id.eq(bare.id)).first_or_fail().await?;
    export_request(&app, &bare2, file).await.assert_forbidden();

    // Inventory: User with requisitions:view taken away by an override.
    let denied = member_in(&t.s.alpha, "Dee Denied", "dee@edges.test", &["inventory_user"]).await?;
    override_access(&t.s.alpha, &denied, &[(Permission::RequisitionsView, false)]).await?;
    app.get(list).acting_as(&denied).await.assert_forbidden();
    let denied2 = User::query().filter(User::id.eq(denied.id)).first_or_fail().await?;
    app.get(format!("/alpha/requisitions/{}", req.id))
        .acting_as(&denied2)
        .await
        .assert_forbidden();

    // Purchase: Manager with data:export taken away: the list, not the file.
    let no_export = member_in(&t.s.alpha, "Ned NoExport", "ned@edges.test", &["purchase_manager"]).await?;
    override_access(&t.s.alpha, &no_export, &[(Permission::DataExport, false)]).await?;
    export_request(&app, &no_export, file).await.assert_forbidden();
    let no_export2 = User::query().filter(User::id.eq(no_export.id)).first_or_fail().await?;
    app.get(list).acting_as(&no_export2).await.assert_ok();

    // View only plus data:export given by override: the file.
    let viewer = member_in(&t.s.alpha, "Vi Viewer", "vi@edges.test", &["inventory_user"]).await?;
    override_access(&t.s.alpha, &viewer, &[(Permission::DataExport, true)]).await?;
    export_request(&app, &viewer, file).await.assert_ok();

    // A super admin, in no group: list with the POs column and Create, and the file.
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@edges.test", is_super_admin: true }).await?;
    let page = props(&app, &admin, list).await;
    assert_eq!(ids(&page), [req.id]);
    assert_eq!(page["canCreate"], true);
    assert!(page["requisitions"]["data"][0].get("purchaseOrders").is_some());
    let admin2 = create!(User::factory() { name: "Sue Super", email: "sue@edges.test", is_super_admin: true }).await?;
    export_request(&app, &admin2, file).await.assert_ok();

    // Refused requests log nothing: two exports went through.
    assert_eq!(export_entries().await?, 2);
    Ok(())
}

#[laravel::test]
async fn waiting_for_me_needs_requisitions_approve(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let rae = member_in(&t.s.alpha, "Rae Requester", "rae@edges.test", &["purchase_user"]).await?;
    let req = requisition(&t.s.alpha, &rae, vec![req_line(&t.bolt, "1")]).await?;
    approvals::submit::<Requisition>(&rae, &t.s.alpha, req.id, approvals::Request::default()).await?;

    // Pat approves: it waits for him. With approve taken away, it no longer does.
    assert_eq!(
        ids(&props(&app, &t.pat, "/alpha/requisitions?waiting_for_me=1").await),
        [req.id]
    );
    let blocked = member_in(&t.s.alpha, "Bo Blocked", "bo@edges.test", &["purchase_manager"]).await?;
    override_access(&t.s.alpha, &blocked, &[(Permission::RequisitionsApprove, false)]).await?;
    assert!(ids(&props(&app, &blocked, "/alpha/requisitions?waiting_for_me=1").await).is_empty());
    Ok(())
}

// --- Group by with filters -----------------------------------------------------------------------

#[laravel::test]
async fn group_counts_follow_every_filter_combined(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    four(&t).await?;
    betas_four(&t).await?;
    let nut = t.nut.id;
    let cases = [
        (
            format!("group_by=state&product={nut}"),
            json!([
                { "key": "to_approve", "label": "To approve", "count": 1 },
                { "key": "approved", "label": "Approved", "count": 1 },
                { "key": "cancelled", "label": "Cancelled", "count": 1 },
            ]),
        ),
        (
            format!("group_by=state&product={nut}&from=2026-12-15"),
            json!([
                { "key": "to_approve", "label": "To approve", "count": 1 },
                { "key": "cancelled", "label": "Cancelled", "count": 1 },
            ]),
        ),
        (
            "group_by=state&search=00004".to_owned(),
            json!([{ "key": "cancelled", "label": "Cancelled", "count": 1 }]),
        ),
        (
            "group_by=state&to_approve=1".to_owned(),
            json!([{ "key": "to_approve", "label": "To approve", "count": 1 }]),
        ),
        (
            "group_by=state&to=2026-12-20&sort=-needed".to_owned(),
            json!([
                { "key": "draft", "label": "Draft", "count": 1 },
                { "key": "to_approve", "label": "To approve", "count": 1 },
            ]),
        ),
        ("group_by=state&state=ordered".to_owned(), json!([])),
        // A Group by the list doesn't offer is dropped: no headers.
        ("group_by=supplier".to_owned(), json!([])),
    ];
    for (query, expected) in cases {
        let page = props(&app, &t.pat, &format!("/alpha/requisitions?{query}")).await;
        assert_eq!(page["groups"], expected, "{query}");
    }
    // Grouped rows come in workflow order, newest first inside a group.
    let page = props(&app, &t.pat, "/alpha/requisitions?group_by=state").await;
    assert_eq!(numbers(&page), ["REQ2600001", "REQ2600002", "REQ2600003", "REQ2600004"]);
    Ok(())
}

// --- Search, tampered filters --------------------------------------------------------------------

#[laravel::test]
async fn percent_and_underscore_are_characters_not_wildcards(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let reqs = four(&t).await?;
    let mut odd = reqs[0].clone();
    audit::transaction(async || {
        update!(odd {
            number: "R%Q_1".to_owned()
        })
        .await
    })
    .await?;
    let pat = &t.pat;
    let listed = |search: &'static str| {
        let app = app.clone();
        let pat = pat.clone();
        async move { numbers(&props(&app, &pat, &format!("/alpha/requisitions?search={search}")).await) }
    };

    assert_eq!(listed("%25").await, ["R%Q_1"]);
    assert_eq!(listed("_").await, ["R%Q_1"]);
    assert_eq!(listed("R%25Q_").await, ["R%Q_1"]);
    assert!(listed("REQ_6").await.is_empty());
    assert!(listed("REQ26%25").await.is_empty());
    assert!(listed("%5C").await.is_empty());
    assert!(listed("%27%20OR%201%3D1%20--").await.is_empty());
    // The export reads the same search.
    let sheet = requisition_exports::sheet(&t.s.alpha, &query(json!({ "search": "_" })), None, true).await?;
    assert_eq!(sheet.rows.len(), 1);
    // Purposes aren't searched: the number only.
    assert!(listed("Alpha").await.is_empty());
    Ok(())
}

#[laravel::test]
async fn tampered_or_impossible_filters_never_fail_the_page(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    four(&t).await?;
    for (url, expected) in [
        ("/alpha/requisitions?state=bogus", 4),
        ("/alpha/requisitions?product=abc", 4),
        ("/alpha/requisitions?product=-1", 0),
        ("/alpha/requisitions?product=99999999", 0),
        ("/alpha/requisitions?from=2026-13-45", 4),
        ("/alpha/requisitions?from=2026-12-31&to=2026-12-01", 0),
        ("/alpha/requisitions?to_approve=yes", 4),
        ("/alpha/requisitions?waiting_for_me=0", 4),
        ("/alpha/requisitions?sort=state", 4),
        ("/alpha/requisitions?page=999", 0),
        ("/alpha/requisitions?page=-3", 4),
        ("/alpha/requisitions?page=abc", 4),
    ] {
        assert_eq!(ids(&props(&app, &t.pat, url).await).len(), expected, "{url}");
    }
    // The export takes them too.
    let before = export_entries().await?;
    export_request(
        &app,
        &t.pat,
        "/alpha/requisitions/export?state=bogus&from=nope&product=abc&per_page=7",
    )
    .await
    .assert_ok();
    assert_eq!(export_entries().await?, before + 1);
    Ok(())
}

// --- Sort stability and page sizes ---------------------------------------------------------------

#[laravel::test]
async fn rows_tied_on_the_sort_keep_one_order_across_pages(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    // 60 requisitions created at the same instant with the same needed-by date.
    bulk(&t.s.alpha, "T", 60).await?;
    db::query!("update requisitions set needed_by = date '2026-12-24'")
        .statement()
        .await?;
    let all: Vec<i64> = Requisition::query()
        .filter(Requisition::company_id.eq(t.s.alpha.id))
        .order_by(Requisition::id.desc())
        .pluck(Requisition::id)
        .await?;

    for sort in ["", "&sort=created", "&sort=needed", "&sort=-needed", "&group_by=state"] {
        let mut seen = Vec::new();
        for page in 1..=3 {
            let url = format!("/alpha/requisitions?per_page=25&page={page}{sort}");
            seen.extend(ids(&props(&app, &t.pat, &url).await));
        }
        assert_eq!(seen.len(), 60, "{sort}");
        let mut unique = seen.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 60, "no row on two pages ({sort})");
        if sort != "&sort=created" {
            assert_eq!(seen, all, "ties fall back to the newest id first ({sort})");
        }
        // Twice the same request gives the same order.
        let again = ids(&props(&app, &t.pat, &format!("/alpha/requisitions?per_page=25{sort}")).await);
        assert_eq!(again, seen[..25], "{sort}");
    }
    // Created, oldest first: ties still settle on the id, oldest first.
    let mut seen = Vec::new();
    for page in 1..=3 {
        seen.extend(ids(&props(
            &app,
            &t.pat,
            &format!("/alpha/requisitions?per_page=25&page={page}&sort=created"),
        )
        .await));
    }
    let mut oldest_first = all.clone();
    oldest_first.reverse();
    assert_eq!(seen, oldest_first);
    Ok(())
}

#[laravel::test]
async fn page_sizes_take_only_25_50_and_100(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    bulk(&t.s.alpha, "P", 101).await?;
    for (per_page, size, rows) in [
        ("25", 25, 25),
        ("50", 50, 50),
        ("100", 100, 100),
        ("7", 50, 50),
        ("0", 50, 50),
        ("-1", 50, 50),
        ("abc", 50, 50),
        ("1000000", 50, 50),
        ("99999999999999999999999", 50, 50),
    ] {
        let page = props(&app, &t.pat, &format!("/alpha/requisitions?per_page={per_page}")).await;
        assert_eq!(page["requisitions"]["per_page"], size, "per_page={per_page}");
        assert_eq!(ids(&page).len(), rows, "per_page={per_page}");
        assert_eq!(page["requisitions"]["total"], 101);
    }
    // The last page of 100 holds the one left over.
    let last = props(&app, &t.pat, "/alpha/requisitions?per_page=100&page=2").await;
    assert_eq!(ids(&last).len(), 1);
    Ok(())
}

// --- The 10,000-row limit ------------------------------------------------------------------------

#[laravel::test]
async fn an_export_over_10000_rows_is_refused_and_logs_nothing(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let real = requisition(&t.s.alpha, &t.pat, vec![req_line(&t.bolt, "1")]).await?;
    bulk(&t.s.alpha, "B", MAX_ROWS as i64 - 1).await?;
    bulk(&t.s.beta, "W", 5).await?;

    // Exactly 10,000 export.
    let sheet = requisition_exports::sheet(&t.s.alpha, &query(json!({})), None, true).await?;
    assert_eq!(sheet.rows.len(), MAX_ROWS);
    export::too_many(sheet.rows.len())?;

    // One more is refused, over HTTP too, and writes no entry.
    bulk(&t.s.alpha, "C", 1).await?;
    let refused = requisition_exports::sheet(&t.s.alpha, &query(json!({})), None, true).await;
    assert!(refused.is_err());
    export_request(&app, &t.pat, "/alpha/requisitions/export")
        .await
        .assert_invalid(&["export"]);
    assert_eq!(export_entries().await?, 0);

    // A filter that narrows it under the limit exports again.
    let pat2 = User::query().filter(User::id.eq(t.pat.id)).first_or_fail().await?;
    export_request(
        &app,
        &pat2,
        &format!("/alpha/requisitions/export?product={}", t.bolt.id),
    )
    .await
    .assert_ok();
    assert_eq!(export_entries().await?, 1);

    // Past the limit the page has no arrows; with a filter it has them again.
    assert_eq!(
        neighbours(&app, &t.pat, &format!("/alpha/requisitions/{}", real.id)).await,
        Value::Null
    );
    let arrows = neighbours(
        &app,
        &t.pat,
        &format!("/alpha/requisitions/{}?product={}", real.id, t.bolt.id),
    )
    .await;
    assert_eq!(arrows["total"], 1);
    Ok(())
}

// --- Arrows at the ends --------------------------------------------------------------------------

#[laravel::test]
async fn the_arrows_stop_at_the_first_and_last_rows(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let reqs = four(&t).await?;
    let url = |index: usize, query: &str| format!("/alpha/requisitions/{}{query}", reqs[index].id);

    // Newest first: REQ2600004 opens the list, REQ2600001 closes it.
    assert_eq!(
        neighbours(&app, &t.pat, &url(3, "")).await,
        json!({ "position": 1, "total": 4, "previousId": null, "nextId": reqs[2].id, "page": 1 })
    );
    assert_eq!(
        neighbours(&app, &t.pat, &url(0, "")).await,
        json!({ "position": 4, "total": 4, "previousId": reqs[1].id, "nextId": null, "page": 1 })
    );
    // Grouped by state: workflow order.
    assert_eq!(
        neighbours(&app, &t.pat, &url(0, "?group_by=state")).await,
        json!({ "position": 1, "total": 4, "previousId": null, "nextId": reqs[1].id, "page": 1 })
    );
    // The only row of a filter has neither arrow.
    assert_eq!(
        neighbours(&app, &t.pat, &url(1, "?to_approve=1")).await,
        json!({ "position": 1, "total": 1, "previousId": null, "nextId": null, "page": 1 })
    );
    // Filters that leave it out: no arrows.
    for query in ["?state=draft", "?search=00004", "?from=2027-01-01", "?waiting_for_me=1"] {
        assert_eq!(neighbours(&app, &t.pat, &url(2, query)).await, Value::Null, "{query}");
    }
    Ok(())
}

// --- Rows ----------------------------------------------------------------------------------------

#[laravel::test]
async fn a_removed_creator_reads_removed_user(app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let gone = member_in(&t.s.alpha, "Gus Gone", "gus@edges.test", &["purchase_user"]).await?;
    requisition(&t.s.alpha, &gone, vec![req_line(&t.bolt, "1")]).await?;
    let gone_id = gone.id;
    db::query!("delete from users where id = {gone_id}").statement().await?;

    let page = props(&app, &t.pat, "/alpha/requisitions").await;
    let row = &page["requisitions"]["data"][0];
    assert!(row["createdBy"].is_null(), "{row}");
    let sheet = requisition_exports::sheet(&t.s.alpha, &query(json!({})), None, false).await?;
    assert!(format!("{:?}", sheet.rows[0]).contains("Removed user"));
    Ok(())
}
