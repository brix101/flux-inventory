//! Edge cases of the bell, the See all list, opening and marking read (Sprint 10, slice 3).

use crate::support::{
    gamma, group, join, member_in, notifications_of, product, put_in_groups, supplier, two_companies,
};
use app::audit;
use app::http::handlers::notifications::opened_from_this_site;
use app::models::{Company, Notification, NotificationData, NotificationKind, Product, User};
use app::notes;
use app::notifications;
use app::records::Target;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Ana views products in Alpha and Beta; Dana in Alpha, Bo in Beta. Hex bolt M8 is Alpha's.
struct People {
    alpha: Company,
    beta: Company,
    ana: User,
    dana: User,
    bo: User,
    bolt: Product,
}

async fn people() -> laravel::Result<People> {
    let s = two_companies().await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@edges.test", &["inventory_user"]).await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["inventory_user"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &["inventory_user"]).await?;
    let bo = member_in(&s.beta, "Bo Beta", "bo@edges.test", &["inventory_user"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    Ok(People {
        alpha: s.alpha,
        beta: s.beta,
        ana,
        dana,
        bo,
        bolt,
    })
}

impl People {
    async fn dana_mentions_ana(&self, body: &str) -> laravel::Result<Notification> {
        notes::post(
            &self.dana,
            &self.alpha,
            &Target::Product(self.bolt.clone()),
            body,
            &[self.ana.id],
        )
        .await?;
        Ok(notifications_of(&self.ana).await?.pop().expect("a notification"))
    }

    async fn bo_mentions_ana(&self, body: &str) -> laravel::Result<Notification> {
        notes::post(
            &self.bo,
            &self.beta,
            &Target::Product(self.bolt.clone()),
            body,
            &[self.ana.id],
        )
        .await?;
        Ok(notifications_of(&self.ana).await?.pop().expect("a notification"))
    }
}

async fn count(app: &Application, user: &User, code: &str) -> Value {
    let response = app.get(format!("/{code}/notifications/count")).acting_as(user).await;
    response.assert_ok();
    response.json()["count"].clone()
}

async fn read_at(id: i64) -> laravel::Result<Option<laravel::time::Timestamp>> {
    Ok(Notification::find(id).await?.expect("still there").read_at)
}

/// The See all page's props for `url`.
async fn see_all(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let page = page.component("notifications/Index");
    json!({
        "notifications": page.prop("notifications").cloned(),
        "filters": page.prop("filters").cloned(),
        "companies": page.prop("companies").cloned(),
    })
}

// --- Ids ----------------------------------------------------------------------------------------------

#[laravel::test]
async fn ids_that_are_not_a_notification_of_yours_are_404_on_open_and_read(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sent = p.dana_mentions_ana("Look.").await?;

    for id in [
        "0",
        "-1",
        &format!("-{}", sent.id),
        "9223372036854775807",
        "99999999999999999999",
        "1.5",
        "1e3",
        "0x1",
        &format!("{}abc", sent.id),
        &format!("{}%20", sent.id),
    ] {
        let status = app
            .get(format!("/alpha/notifications/{id}"))
            .acting_as(&p.ana)
            .await
            .status()
            .as_u16();
        assert_eq!(status, 404, "GET /alpha/notifications/{id}");
        let status = app
            .post(format!("/alpha/notifications/{id}/read"))
            .acting_as(&p.ana)
            .await
            .status()
            .as_u16();
        assert_eq!(status, 404, "POST /alpha/notifications/{id}/read");
    }
    assert_eq!(read_at(sent.id).await?, None);

    Ok(())
}

#[laravel::test]
async fn a_super_admin_cannot_open_or_read_someone_elses_notification(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sent = p.dana_mentions_ana("Look.").await?;
    let root = User::factory().super_admin().create().await?;

    for code in ["alpha", "beta"] {
        let status = app
            .get(format!("/{code}/notifications/{}", sent.id))
            .acting_as(&root)
            .await
            .status()
            .as_u16();
        assert!(status == 403 || status == 404, "{code}: {status}");
        let status = app
            .post(format!("/{code}/notifications/{}/read", sent.id))
            .acting_as(&root)
            .await
            .status()
            .as_u16();
        assert!(status == 403 || status == 404, "{code}: {status}");
    }
    assert_eq!(read_at(sent.id).await?, None);

    Ok(())
}

#[laravel::test]
async fn the_fixed_paths_are_never_a_notification_with_any_method(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sent = p.dana_mentions_ana("Look.").await?;

    // `read-all` only takes POST: a GET is refused, reading nothing.
    let status = app
        .get("/alpha/notifications/read-all")
        .acting_as(&p.ana)
        .await
        .status()
        .as_u16();
    assert!(status == 404 || status == 405, "GET read-all: {status}");
    // A POST to `count` or `latest` reads nothing either.
    for url in ["/alpha/notifications/count", "/alpha/notifications/latest"] {
        let status = app.post(url).acting_as(&p.ana).await.status().as_u16();
        assert!(status == 404 || status == 405, "POST {url}: {status}");
    }
    // `/count/read` and `/latest/read` aren't ids.
    for url in ["/alpha/notifications/count/read", "/alpha/notifications/latest/read"] {
        app.post(url).acting_as(&p.ana).await.assert_not_found();
    }
    assert_eq!(read_at(sent.id).await?, None);
    assert_eq!(count(&app, &p.ana, "alpha").await, json!(1));

    Ok(())
}

// --- Opening ------------------------------------------------------------------------------------------

#[laravel::test]
async fn opening_again_keeps_the_first_read_time_and_still_redirects(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sent = p.dana_mentions_ana("Look.").await?;
    let url = format!("/beta/notifications/{}", sent.id);

    app.get(&url)
        .acting_as(&p.ana)
        .await
        .assert_redirect_to(format!("/alpha/products/{}", p.bolt.id));
    let first = read_at(sent.id).await?;
    assert!(first.is_some());

    app.travel_to("2030-01-01T00:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    app.get(&url)
        .acting_as(&p.ana)
        .await
        .assert_redirect_to(format!("/alpha/products/{}", p.bolt.id));
    assert_eq!(read_at(sent.id).await?, first);

    Ok(())
}

#[laravel::test]
async fn only_an_open_from_our_own_pages_or_the_address_bar_marks_read(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let typed = p.dana_mentions_ana("Typed").await?;
    let sibling = p.dana_mentions_ana("Sibling").await?;
    let foreign = p.dana_mentions_ana("Foreign").await?;

    // Typed into the address bar or bookmarked: `none`.
    app.get(format!("/alpha/notifications/{}", typed.id))
        .acting_as(&p.ana)
        .header("sec-fetch-site", "none")
        .await
        .assert_redirect_to(format!("/alpha/products/{}", p.bolt.id));
    // A sibling subdomain or another site still lands on the record, unread.
    for (sent, site) in [(&sibling, "same-site"), (&foreign, "cross-site")] {
        app.get(format!("/alpha/notifications/{}", sent.id))
            .acting_as(&p.ana)
            .header("sec-fetch-site", site)
            .await
            .assert_redirect_to(format!("/alpha/products/{}", p.bolt.id));
    }

    assert!(read_at(typed.id).await?.is_some());
    assert_eq!(read_at(sibling.id).await?, None, "a same-site open marked it read");
    assert_eq!(read_at(foreign.id).await?, None, "a cross-site open marked it read");

    Ok(())
}

#[test]
fn without_sec_fetch_site_only_a_referer_on_our_host_counts() {
    let host = Some("localhost:8000");
    for (site, referer, expected) in [
        (Some("same-origin"), None, true),
        (Some("none"), None, true),
        (Some("same-site"), Some("http://localhost:8000/alpha"), false),
        (Some("cross-site"), Some("http://localhost:8000/alpha"), false),
        (Some("Same-Origin"), None, false),
        (None, Some("http://localhost:8000/alpha/products"), true),
        (None, Some("HTTPS://LOCALHOST:8000"), true),
        (None, Some("http://localhost:8000?x=1"), true),
        (None, None, false),
        (None, Some("http://evil.example/alpha"), false),
        (None, Some("http://localhost:8000.evil.example/"), false),
        (None, Some("http://localhost:8000@evil.example/"), false),
        (None, Some("http://evil.example@localhost:8000/"), false),
        (None, Some("http://localhost/alpha"), false),
        (None, Some("javascript://localhost:8000/"), false),
        (None, Some("/alpha/products"), false),
        (None, Some(""), false),
    ] {
        assert_eq!(
            opened_from_this_site(site, referer, host),
            expected,
            "site {site:?}, referer {referer:?}"
        );
    }
    assert!(!opened_from_this_site(None, Some("http://localhost:8000/"), None));
}

#[laravel::test]
async fn marking_read_from_another_site_is_refused(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sent = p.dana_mentions_ana("Look.").await?;

    let response = app
        .post(format!("/alpha/notifications/{}/read", sent.id))
        .acting_as(&p.ana)
        .header("sec-fetch-site", "cross-site")
        .await;
    assert!(response.status().is_client_error(), "got {}", response.status());
    let response = app
        .post("/alpha/notifications/read-all")
        .acting_as(&p.ana)
        .header("sec-fetch-site", "cross-site")
        .await;
    assert!(response.status().is_client_error(), "got {}", response.status());

    assert_eq!(read_at(sent.id).await?, None);

    Ok(())
}

#[laravel::test]
async fn after_losing_products_view_in_alpha_the_line_is_redacted_there_only_and_opening_is_403(
    app: Application,
) -> laravel::Result<()> {
    let p = people().await?;
    let from_alpha = p.dana_mentions_ana("Alpha secret").await?;
    let from_beta = p.bo_mentions_ana("Beta words").await?;
    // Before any of Ana's requests loads her permissions: she leaves Alpha's only products group.
    group(&p.alpha, "inventory_user").await?.users().detach(&p.ana).await?;

    let response = app.get("/beta/notifications/latest").acting_as(&p.ana).await;
    response.assert_ok();
    let lines = response.json().as_array().cloned().unwrap();
    assert_eq!(lines.len(), 2);
    let beta_line = &lines[0];
    let alpha_line = &lines[1];
    assert_eq!(beta_line["id"], json!(from_beta.id));
    assert_eq!(beta_line["label"], "Hex bolt M8");
    assert_eq!(beta_line["data"], json!({ "excerpt": "Beta words" }));
    assert_eq!(alpha_line["id"], json!(from_alpha.id));
    assert_eq!(alpha_line["label"], Value::Null);
    assert_eq!(alpha_line["data"], json!({}));
    assert_eq!(alpha_line["company"]["name"], "Alpha");
    assert!(!alpha_line.to_string().contains("Hex bolt"));
    assert!(!alpha_line.to_string().contains("secret"));

    // See all redacts the same way.
    let page = see_all(&app, &p.ana, "/beta/notifications").await;
    let page_lines = page["notifications"]["data"].as_array().unwrap();
    assert_eq!(page_lines[1]["label"], Value::Null);
    assert!(!page_lines[1].to_string().contains("secret"));

    // Opening marks it read and goes to See all in the company of the URL, never naming the product.
    app.get(format!("/beta/notifications/{}", from_alpha.id))
        .acting_as(&p.ana)
        .await
        .assert_redirect_to("/beta/notifications");
    assert!(read_at(from_alpha.id).await?.is_some());
    // The product page itself still refuses her.
    app.get(format!("/alpha/products/{}", p.bolt.id))
        .acting_as(&p.ana)
        .await
        .assert_forbidden();
    // Beta's line, which she can still view, still goes to the product.
    app.get(format!("/alpha/notifications/{}", from_beta.id))
        .acting_as(&p.ana)
        .await
        .assert_redirect_to(format!("/beta/products/{}", p.bolt.id));

    Ok(())
}

#[laravel::test]
async fn a_check_request_on_a_contact_the_reader_cannot_view_drops_its_name_and_message(
    app: Application,
) -> laravel::Result<()> {
    let p = people().await?;
    let acme = supplier(&p.alpha, "Acme Supply").await?;
    // Sal sees customers only, never suppliers.
    let sal = member_in(&p.alpha, "Sal Sales", "sal@edges.test", &["sales_manager"]).await?;
    let sent = audit::transaction(async || {
        notifications::send(
            Some(&p.dana),
            sal.id,
            &p.alpha,
            NotificationKind::CheckRequested,
            &Target::Partner(acme.clone()),
            NotificationData {
                message: Some("Their bank details changed".to_owned()),
                ..NotificationData::default()
            },
        )
        .await
    })
    .await?;

    let response = app.get("/alpha/notifications/latest").acting_as(&sal).await;
    response.assert_ok();
    let line = response.json()[0].clone();
    assert_eq!(line["kind"], "check_requested");
    assert_eq!(line["recordType"], "partner");
    assert_eq!(line["label"], Value::Null);
    assert_eq!(line["data"], json!({}));
    assert!(!line.to_string().contains("Acme"));
    assert!(!line.to_string().contains("bank"));

    app.get(format!("/alpha/notifications/{}", sent.id))
        .acting_as(&sal)
        .await
        .assert_redirect_to("/alpha/notifications");
    assert!(read_at(sent.id).await?.is_some());

    Ok(())
}

// --- A left company --------------------------------------------------------------------------------------

#[laravel::test]
async fn a_left_company_is_untouched_by_read_all_and_comes_back_unread(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let from_alpha = p.dana_mentions_ana("From Alpha").await?;
    let from_beta = p.bo_mentions_ana("From Beta").await?;
    p.alpha.users().detach(&p.ana).await?;

    // The company filter can't reach the left company's lines.
    let page = see_all(&app, &p.ana, &format!("/beta/notifications?company={}", p.alpha.id)).await;
    assert_eq!(page["notifications"]["total"], json!(0));
    let codes: Vec<&str> = page["companies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|company| company["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["beta"]);

    app.post("/beta/notifications/read-all")
        .acting_as(&p.ana)
        .await
        .assert_redirect();
    assert!(read_at(from_beta.id).await?.is_some());
    assert_eq!(read_at(from_alpha.id).await?, None);

    // Back in Alpha: it counts again, unread.
    join(&p.alpha, &p.ana).await?;
    assert_eq!(count(&app, &p.ana, "beta").await, json!(1));

    Ok(())
}

// --- See all: filters, page sizes, pagination ------------------------------------------------------------

#[laravel::test]
async fn the_company_filter_never_reaches_beyond_the_users_own_companies(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    p.dana_mentions_ana("From Alpha").await?;
    p.bo_mentions_ana("From Beta").await?;
    let gamma = gamma().await?;
    // Bo is in Gamma; a notification for Bo there must never show up for Ana.
    join(&gamma, &p.bo).await?;

    for company in [gamma.id.to_string(), "-1".to_owned(), "0".to_owned()] {
        let page = see_all(&app, &p.ana, &format!("/alpha/notifications?company={company}")).await;
        assert_eq!(page["notifications"]["total"], json!(0), "company={company}");
    }
    // Not a number: ignored, so everything shows.
    let page = see_all(&app, &p.ana, "/alpha/notifications?company=beta").await;
    assert_eq!(page["notifications"]["total"], json!(2));
    let page = see_all(&app, &p.ana, "/alpha/notifications?company=").await;
    assert_eq!(page["notifications"]["total"], json!(2));
    // Any other `show` lists everything and is dropped from the filters.
    for show in ["UNREAD", "read", "%3Cb%3E"] {
        let page = see_all(&app, &p.ana, &format!("/alpha/notifications?show={show}")).await;
        assert_eq!(page["notifications"]["total"], json!(2), "show={show}");
        assert_eq!(page["filters"]["show"], Value::Null, "show={show}");
    }

    Ok(())
}

#[laravel::test]
async fn odd_page_sizes_and_pages_fall_back_instead_of_failing(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    for n in 1..=3 {
        p.dana_mentions_ana(&format!("Note {n}")).await?;
    }

    for per_page in ["7", "0", "-25", "abc", "1000", "25.0", ""] {
        let page = see_all(&app, &p.ana, &format!("/alpha/notifications?per_page={per_page}")).await;
        assert_eq!(page["notifications"]["per_page"], json!(50), "per_page={per_page}");
        assert_eq!(page["notifications"]["total"], json!(3), "per_page={per_page}");
    }
    for (query, len) in [("page=999", 0), ("page=0", 3), ("page=-1", 3), ("page=abc", 3)] {
        let page = see_all(&app, &p.ana, &format!("/alpha/notifications?{query}")).await;
        assert_eq!(
            page["notifications"]["data"].as_array().map(Vec::len),
            Some(len),
            "{query}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn page_links_keep_the_filters_and_never_name_the_request_host(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    for n in 1..=26 {
        p.bo_mentions_ana(&format!("Note {n}")).await?;
    }

    let response = app
        .get(format!(
            "/alpha/notifications?company={}&show=unread&per_page=25",
            p.beta.id
        ))
        .acting_as(&p.ana)
        .header("host", "evil.example")
        .await;
    let page = response.assert_ok().assert_inertia();
    let next = page
        .prop("notifications.next_page_url")
        .and_then(Value::as_str)
        .expect("a next page")
        .to_owned();
    assert!(next.starts_with("/alpha/notifications?"), "{next}");
    assert!(!next.contains("evil"), "{next}");
    assert!(next.contains(&format!("company={}", p.beta.id)), "{next}");
    assert!(next.contains("show=unread"), "{next}");
    assert!(next.contains("per_page=25"), "{next}");
    assert!(next.contains("page=2"), "{next}");
    assert_eq!(
        page.prop("filters"),
        Some(&json!({ "company": p.beta.id, "show": "unread", "per_page": 25 }))
    );

    Ok(())
}

// --- Limits -------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_latest_lines_are_limited_to_60_a_minute(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    app.freeze_time();

    for _ in 0..60 {
        app.get("/alpha/notifications/latest")
            .acting_as(&p.ana)
            .await
            .assert_ok();
    }
    app.get("/beta/notifications/latest")
        .acting_as(&p.ana)
        .await
        .assert_status(429);
    // Another user has their own allowance.
    app.get("/alpha/notifications/latest")
        .acting_as(&p.dana)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn the_count_is_exact_above_99(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    audit::transaction(async || {
        for n in 0..150 {
            notifications::send(
                Some(&p.dana),
                p.ana.id,
                &p.alpha,
                NotificationKind::Mentioned,
                &Target::Product(p.bolt.clone()),
                NotificationData {
                    excerpt: Some(format!("{n}")),
                    ..NotificationData::default()
                },
            )
            .await?;
        }
        Ok(())
    })
    .await?;

    assert_eq!(count(&app, &p.ana, "beta").await, json!(150));
    let response = app.get("/alpha/dashboard").acting_as(&p.ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("unreadNotifications"), Some(&json!(150)));

    Ok(())
}

// --- Guests ------------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_guest_reaches_no_route_and_marks_nothing_read(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sent = p.dana_mentions_ana("Look.").await?;

    for url in [
        "/alpha/notifications".to_owned(),
        "/alpha/notifications/count".to_owned(),
        "/alpha/notifications/latest".to_owned(),
        format!("/alpha/notifications/{}", sent.id),
    ] {
        let response = app.get(&url).await;
        let status = response.status().as_u16();
        assert!(status == 401 || status == 302 || status == 303, "GET {url}: {status}");
        if status != 401 {
            response.assert_redirect_to("/login");
        }
    }
    for url in [
        format!("/alpha/notifications/{}/read", sent.id),
        "/alpha/notifications/read-all".to_owned(),
    ] {
        let response = app.post(&url).await;
        let status = response.status().as_u16();
        assert!(
            status == 401 || status == 302 || status == 303 || status == 419,
            "POST {url}: {status}"
        );
    }
    assert_eq!(read_at(sent.id).await?, None);

    Ok(())
}

// --- What the JSON carries ----------------------------------------------------------------------------------

#[laravel::test]
async fn a_line_carries_only_what_the_sentence_needs(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    p.dana_mentions_ana("Two boxes short.").await?;

    let response = app.get("/alpha/notifications/latest").acting_as(&p.ana).await;
    response.assert_ok().assert_header("content-type", "application/json");
    let line = response.json()[0].clone();
    let mut keys: Vec<&str> = line.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "actorName",
            "company",
            "createdAt",
            "data",
            "id",
            "kind",
            "label",
            "readAt",
            "recordType"
        ]
    );
    let mut company_keys: Vec<&str> = line["company"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    company_keys.sort_unstable();
    assert_eq!(company_keys, ["code", "currency", "id", "name"]);
    assert_eq!(line["data"], json!({ "excerpt": "Two boxes short." }));
    // No user ids, actor ids or record ids.
    let text = line.to_string();
    assert!(!text.contains("user"), "{text}");
    assert!(!text.contains("actorId"), "{text}");
    assert!(!text.contains("recordId"), "{text}");

    // The page's lines have the same shape.
    let page = see_all(&app, &p.ana, "/alpha/notifications").await;
    let page_line = &page["notifications"]["data"][0];
    assert_eq!(page_line, &line);

    Ok(())
}
