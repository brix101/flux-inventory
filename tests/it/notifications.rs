//! The bell, the notification list, opening and marking read (Sprint 10, slice 3).

use crate::support::{customer, join, member_in, notifications_of, product, put_in_groups, two_companies};
use app::audit;
use app::models::{Company, Notification, NotificationData, NotificationKind, Product, User};
use app::notes;
use app::notifications;
use app::records::Target;
use laravel::model::update;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Ana sees products in Alpha and Beta; Dana in Alpha, Bo in Beta. Hex bolt M8 is Alpha's.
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
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@bell.test", &["inventory_user"]).await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["inventory_user"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@bell.test", &["inventory_user"]).await?;
    let bo = member_in(&s.beta, "Bo Beta", "bo@bell.test", &["inventory_user"]).await?;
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
    /// Dana mentions Ana on the bolt in Alpha; returns Ana's new notification.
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

    /// Bo mentions Ana on the bolt in Beta.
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

/// The bell's count for `user` from `code`'s endpoint.
async fn count(app: &Application, user: &User, code: &str) -> Value {
    let response = app.get(format!("/{code}/notifications/count")).acting_as(user).await;
    response.assert_ok();
    response.json()["count"].clone()
}

async fn latest(app: &Application, user: &User, code: &str) -> Vec<Value> {
    let response = app.get(format!("/{code}/notifications/latest")).acting_as(user).await;
    response.assert_ok();
    response.json().as_array().cloned().expect("a list of lines")
}

async fn read_at(id: i64) -> laravel::Result<Option<laravel::time::Timestamp>> {
    Ok(Notification::find(id).await?.expect("still there").read_at)
}

// --- Count ------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_mention_counts_on_every_company_page_until_opened(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sent = p.dana_mentions_ana("Two boxes short.").await?;

    let response = app.get("/alpha/notifications/count").acting_as(&p.ana).await;
    response.assert_ok().assert_header("cache-control", "private, no-store");
    assert_eq!(response.json(), json!({ "count": 1 }));
    assert_eq!(count(&app, &p.ana, "beta").await, json!(1));
    assert_eq!(count(&app, &p.dana, "alpha").await, json!(0));

    // Opening it marks it read and goes to the product in Alpha.
    app.get(format!("/alpha/notifications/{}", sent.id))
        .acting_as(&p.ana)
        .await
        .assert_redirect_to(format!("/alpha/products/{}", p.bolt.id));
    assert!(read_at(sent.id).await?.is_some());
    assert_eq!(count(&app, &p.ana, "alpha").await, json!(0));
    assert_eq!(count(&app, &p.ana, "beta").await, json!(0));

    Ok(())
}

#[laravel::test]
async fn opening_from_another_company_goes_to_the_record_in_its_own(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    // Permissions load once per test: give the contact access before anyone's are read.
    let acme = customer(&p.alpha, "Acme Trading").await?;
    put_in_groups(&p.alpha, &p.ana, &["sales_manager"]).await?;
    let sal = member_in(&p.alpha, "Sal Sales", "sal@bell.test", &["sales_manager"]).await?;
    notes::request_check(&sal, &p.alpha, &Target::Partner(acme.clone()), p.ana.id, "Terms?").await?;
    let asked = notifications_of(&p.ana).await?.pop().unwrap();
    let sent = p.dana_mentions_ana("Look.").await?;

    app.get(format!("/beta/notifications/{}", sent.id))
        .acting_as(&p.ana)
        .await
        .assert_redirect_to(format!("/alpha/products/{}", p.bolt.id));
    app.get(format!("/beta/notifications/{}", asked.id))
        .acting_as(&p.ana)
        .await
        .assert_redirect_to(format!("/alpha/contacts/{}", acme.id));

    Ok(())
}

#[laravel::test]
async fn a_guest_gets_401_from_the_json_endpoints(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    p.dana_mentions_ana("Look.").await?;

    for url in ["/alpha/notifications/count", "/alpha/notifications/latest"] {
        app.get(url)
            .header("sec-fetch-dest", "empty")
            .await
            .assert_unauthorized();
    }

    Ok(())
}

#[laravel::test]
async fn the_count_is_limited_to_120_a_minute(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    app.freeze_time();

    for _ in 0..120 {
        app.get("/alpha/notifications/count")
            .acting_as(&p.ana)
            .await
            .assert_ok();
    }
    app.get("/alpha/notifications/count")
        .acting_as(&p.ana)
        .await
        .assert_status(429);

    Ok(())
}

// --- The bell's latest lines ------------------------------------------------------------------------

#[laravel::test]
async fn the_bell_lists_the_latest_20_from_every_company_newest_first(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    for n in 1..=21 {
        p.dana_mentions_ana(&format!("Alpha {n}")).await?;
    }
    p.bo_mentions_ana("From Beta").await?;

    let response = app.get("/alpha/notifications/latest").acting_as(&p.ana).await;
    response.assert_ok().assert_header("cache-control", "private, no-store");
    let lines = response.json().as_array().cloned().unwrap();
    assert_eq!(lines.len(), 20);
    assert_eq!(lines[0]["company"]["code"], "beta");
    assert_eq!(lines[0]["actorName"], "Bo Beta");
    assert_eq!(lines[0]["label"], "Hex bolt M8");
    assert_eq!(lines[0]["data"], json!({ "excerpt": "From Beta" }));
    assert_eq!(lines[1]["data"]["excerpt"], "Alpha 21");
    assert_eq!(lines[1]["company"]["code"], "alpha");
    assert_eq!(lines[1]["kind"], "mentioned");
    assert_eq!(lines[1]["recordType"], "product");
    assert_eq!(lines[19]["data"]["excerpt"], "Alpha 3");

    // Never someone else's.
    assert!(latest(&app, &p.dana, "alpha").await.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_line_drops_the_name_and_text_once_the_reader_cannot_view_and_opening_goes_to_see_all(
    app: Application,
) -> laravel::Result<()> {
    let p = people().await?;
    // Mia has no groups in Alpha: she can't view products.
    let mia = User::query()
        .filter(User::email.eq("mia@member.test"))
        .first_or_fail()
        .await?;
    let sent = audit::transaction(async || {
        notifications::send(
            Some(&p.dana),
            mia.id,
            &p.alpha,
            NotificationKind::Mentioned,
            &Target::Product(p.bolt.clone()),
            NotificationData {
                excerpt: Some("Secret.".to_owned()),
                ..NotificationData::default()
            },
        )
        .await
    })
    .await?;

    let lines = latest(&app, &mia, "alpha").await;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["label"], Value::Null);
    assert_eq!(lines[0]["data"], json!({}));
    assert!(!lines[0].to_string().contains("Hex bolt"));
    assert!(!lines[0].to_string().contains("Secret"));

    // The redirect never names the record: it goes to See all, and the line is read.
    app.get(format!("/alpha/notifications/{}", sent.id))
        .acting_as(&mia)
        .await
        .assert_redirect_to("/alpha/notifications");
    assert!(read_at(sent.id).await?.is_some());

    Ok(())
}

// --- Another user's, a left or deactivated company ---------------------------------------------------

#[laravel::test]
async fn another_users_notification_is_404_on_open_and_read(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sent = p.dana_mentions_ana("Look.").await?;

    app.get(format!("/alpha/notifications/{}", sent.id))
        .acting_as(&p.dana)
        .await
        .assert_not_found();
    app.post(format!("/alpha/notifications/{}/read", sent.id))
        .acting_as(&p.dana)
        .await
        .assert_not_found();
    // Bo can't even reach it from his own company.
    app.get(format!("/beta/notifications/{}", sent.id))
        .acting_as(&p.bo)
        .await
        .assert_not_found();
    assert_eq!(read_at(sent.id).await?, None);

    // An id that doesn't exist, or isn't a number.
    app.get(format!("/alpha/notifications/{}", sent.id + 1000))
        .acting_as(&p.ana)
        .await
        .assert_not_found();
    app.get("/alpha/notifications/abc")
        .acting_as(&p.ana)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_left_company_hides_its_notifications_everywhere(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let from_alpha = p.dana_mentions_ana("From Alpha").await?;
    p.bo_mentions_ana("From Beta").await?;

    p.alpha.users().detach(&p.ana).await?;

    assert_eq!(count(&app, &p.ana, "beta").await, json!(1));
    let lines = latest(&app, &p.ana, "beta").await;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["company"]["code"], "beta");
    let page = app.get("/beta/notifications").acting_as(&p.ana).await;
    let page = page.assert_ok().assert_inertia();
    assert_eq!(page.prop("notifications.total"), Some(&json!(1)));
    app.get(format!("/beta/notifications/{}", from_alpha.id))
        .acting_as(&p.ana)
        .await
        .assert_not_found();
    app.post(format!("/beta/notifications/{}/read", from_alpha.id))
        .acting_as(&p.ana)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_deactivated_company_hides_its_notifications_everywhere(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let from_alpha = p.dana_mentions_ana("From Alpha").await?;
    p.bo_mentions_ana("From Beta").await?;

    let mut alpha = p.alpha.clone();
    audit::transaction(async || {
        update!(alpha { is_active: false }).await?;
        Ok(())
    })
    .await?;

    assert_eq!(count(&app, &p.ana, "beta").await, json!(1));
    assert_eq!(latest(&app, &p.ana, "beta").await.len(), 1);
    app.get(format!("/beta/notifications/{}", from_alpha.id))
        .acting_as(&p.ana)
        .await
        .assert_not_found();

    // Mark all read leaves the hidden one alone: it shows unread if Alpha comes back.
    app.post("/beta/notifications/read-all")
        .acting_as(&p.ana)
        .await
        .assert_redirect();
    assert_eq!(read_at(from_alpha.id).await?, None);

    Ok(())
}

// --- Marking read --------------------------------------------------------------------------------------

#[laravel::test]
async fn mark_all_read_zeroes_the_count_in_every_company(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    p.dana_mentions_ana("From Alpha").await?;
    p.bo_mentions_ana("From Beta").await?;
    notes::post(
        &p.ana,
        &p.alpha,
        &Target::Product(p.bolt.clone()),
        "Dana?",
        &[p.dana.id],
    )
    .await?;
    assert_eq!(count(&app, &p.ana, "alpha").await, json!(2));

    app.post("/alpha/notifications/read-all")
        .acting_as(&p.ana)
        .from("/alpha/notifications")
        .await
        .assert_redirect_to("/alpha/notifications");

    assert_eq!(count(&app, &p.ana, "alpha").await, json!(0));
    assert_eq!(count(&app, &p.ana, "beta").await, json!(0));
    assert!(notifications_of(&p.ana).await?.iter().all(|n| n.read_at.is_some()));
    // Dana's own stays unread.
    assert_eq!(count(&app, &p.dana, "alpha").await, json!(1));

    Ok(())
}

#[laravel::test]
async fn mark_read_marks_only_that_one_and_keeps_its_first_time(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let first = p.dana_mentions_ana("One").await?;
    let second = p.bo_mentions_ana("Two").await?;

    // From Alpha, a notification in Beta.
    app.post(format!("/alpha/notifications/{}/read", second.id))
        .acting_as(&p.ana)
        .from("/alpha/products")
        .await
        .assert_redirect_to("/alpha/products");
    let read = read_at(second.id).await?;
    assert!(read.is_some());
    assert_eq!(read_at(first.id).await?, None);
    assert_eq!(count(&app, &p.ana, "alpha").await, json!(1));

    // Again: still read, at the same time.
    app.post(format!("/alpha/notifications/{}/read", second.id))
        .acting_as(&p.ana)
        .await
        .assert_redirect();
    assert_eq!(read_at(second.id).await?, read);

    Ok(())
}

#[laravel::test]
async fn opening_from_another_site_redirects_without_marking_read(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sent = p.dana_mentions_ana("Look.").await?;

    app.get(format!("/alpha/notifications/{}", sent.id))
        .acting_as(&p.ana)
        .header("sec-fetch-site", "cross-site")
        .await
        .assert_redirect_to(format!("/alpha/products/{}", p.bolt.id));
    assert_eq!(read_at(sent.id).await?, None);
    // Nor a prefetch, which the user may never open.
    app.get(format!("/alpha/notifications/{}", sent.id))
        .acting_as(&p.ana)
        .header("sec-purpose", "prefetch")
        .await
        .assert_redirect_to(format!("/alpha/products/{}", p.bolt.id));
    assert_eq!(read_at(sent.id).await?, None);
    // Nor from a sibling subdomain.
    app.get(format!("/alpha/notifications/{}", sent.id))
        .acting_as(&p.ana)
        .header("sec-fetch-site", "same-site")
        .await
        .assert_redirect_to(format!("/alpha/products/{}", p.bolt.id));
    assert_eq!(read_at(sent.id).await?, None);
    // Typed or bookmarked (`none`) counts as this site.
    app.get(format!("/alpha/notifications/{}", sent.id))
        .acting_as(&p.ana)
        .header("sec-fetch-site", "none")
        .await
        .assert_redirect();
    assert!(read_at(sent.id).await?.is_some());

    Ok(())
}

#[test]
fn only_a_visit_from_this_site_counts() {
    use app::http::handlers::notifications::opened_from_this_site as from_here;

    let host = Some("localhost:8000");
    assert!(from_here(Some("same-origin"), None, host));
    assert!(from_here(Some("none"), None, host));
    assert!(!from_here(
        Some("cross-site"),
        Some("http://localhost:8000/alpha"),
        host
    ));
    assert!(!from_here(Some("same-site"), Some("http://localhost:8000/alpha"), host));
    // Without the header, only a Referer on this host counts.
    assert!(from_here(None, Some("http://localhost:8000/alpha/products"), host));
    assert!(from_here(None, Some("https://LOCALHOST:8000?x=1"), host));
    assert!(!from_here(None, None, host));
    assert!(!from_here(None, Some("http://evil.test/localhost:8000"), host));
    assert!(!from_here(None, Some("http://localhost:8000@evil.test/"), host));
    assert!(!from_here(None, Some("http://localhost:8001/alpha"), host));
    assert!(!from_here(None, Some("javascript://localhost:8000/"), host));
    assert!(!from_here(None, Some("http://localhost:8000/alpha"), None));
}

#[laravel::test]
async fn the_fixed_paths_are_not_taken_for_a_notification(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    p.dana_mentions_ana("Look.").await?;

    let response = app.get("/alpha/notifications/count").acting_as(&p.ana).await;
    response.assert_ok();
    assert_eq!(response.json(), json!({ "count": 1 }));
    let response = app.get("/alpha/notifications/latest").acting_as(&p.ana).await;
    response.assert_ok();
    assert!(response.json().is_array());
    app.post("/alpha/notifications/read-all")
        .acting_as(&p.ana)
        .await
        .assert_redirect();
    assert_eq!(count(&app, &p.ana, "alpha").await, json!(0));

    Ok(())
}

// --- See all ------------------------------------------------------------------------------------------

#[laravel::test]
async fn see_all_lists_every_company_and_filters_by_company_and_unread(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let read = p.dana_mentions_ana("Read one").await?;
    p.dana_mentions_ana("Alpha unread").await?;
    p.bo_mentions_ana("Beta unread").await?;
    app.post(format!("/alpha/notifications/{}/read", read.id))
        .acting_as(&p.ana)
        .await
        .assert_redirect();

    let excerpts = async |url: &str| -> Vec<String> {
        let response = app.get(url).acting_as(&p.ana).await;
        let page = response.assert_ok().assert_inertia();
        page.prop("notifications.data")
            .and_then(Value::as_array)
            .expect("lines")
            .iter()
            .map(|line| line["data"]["excerpt"].as_str().unwrap().to_owned())
            .collect()
    };

    assert_eq!(
        excerpts("/alpha/notifications").await,
        ["Beta unread", "Alpha unread", "Read one"]
    );
    assert_eq!(
        excerpts(&format!("/alpha/notifications?company={}", p.beta.id)).await,
        ["Beta unread"]
    );
    assert_eq!(
        excerpts("/beta/notifications?show=unread").await,
        ["Beta unread", "Alpha unread"]
    );
    assert_eq!(
        excerpts(&format!("/alpha/notifications?show=unread&company={}", p.alpha.id)).await,
        ["Alpha unread"]
    );

    let response = app.get("/alpha/notifications").acting_as(&p.ana).await;
    let page = response.assert_ok().assert_inertia();
    let page = page.component("notifications/Index");
    assert_eq!(page.prop("notifications.total"), Some(&json!(3)));
    assert_eq!(page.prop("unreadNotifications"), Some(&json!(2)));
    let companies: Vec<&str> = page
        .prop("companies")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .map(|company| company["code"].as_str().unwrap())
        .collect();
    assert_eq!(companies, ["alpha", "beta"]);

    // Dana's page has none of Ana's.
    let response = app.get("/alpha/notifications").acting_as(&p.dana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("notifications.total"), Some(&json!(0)));

    Ok(())
}

#[laravel::test]
async fn see_all_pages_by_the_chosen_size(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    for n in 1..=27 {
        p.dana_mentions_ana(&format!("Note {n}")).await?;
    }

    let response = app
        .get("/alpha/notifications?per_page=25&page=2")
        .acting_as(&p.ana)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("notifications.total"), Some(&json!(27)));
    assert_eq!(page.prop("notifications.last_page"), Some(&json!(2)));
    let data = page.prop("notifications.data").and_then(Value::as_array).unwrap();
    assert_eq!(data.len(), 2);
    assert_eq!(data[1]["data"]["excerpt"], "Note 1");
    let next = page
        .prop("notifications.prev_page_url")
        .and_then(Value::as_str)
        .unwrap();
    assert!(next.starts_with("/alpha/notifications?"), "{next}");
    assert!(next.contains("per_page=25"), "{next}");

    Ok(())
}

#[laravel::test]
async fn see_all_is_only_for_members_of_the_company_in_the_url(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    p.dana_mentions_ana("Look.").await?;

    crate::support::assert_cannot_reach(&app, &p.dana, "/beta/notifications").await;
    crate::support::assert_cannot_reach(&app, &p.dana, "/beta/notifications/count").await;
    crate::support::assert_cannot_reach(&app, &p.dana, "/beta/notifications/latest").await;

    Ok(())
}

#[laravel::test]
async fn your_own_notification_is_refused_through_a_company_you_are_not_in(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let gamma = crate::support::gamma().await?;
    let sent = p.dana_mentions_ana("Look.").await?;

    crate::support::assert_cannot_reach(&app, &p.ana, &format!("/gamma/notifications/{}", sent.id)).await;
    let status = app
        .post(format!("/gamma/notifications/{}/read", sent.id))
        .acting_as(&p.ana)
        .await
        .status()
        .as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    crate::support::assert_cannot_reach(&app, &p.ana, "/gamma/notifications/count").await;
    assert_eq!(read_at(sent.id).await?, None);

    // Filtering See all by a company you're not in lists nothing.
    for url in [
        format!("/alpha/notifications?company={}", gamma.id),
        format!("/alpha/notifications?company={}", p.alpha.id + p.beta.id + gamma.id),
    ] {
        let response = app.get(&url).acting_as(&p.ana).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(page.prop("notifications.total"), Some(&json!(0)), "{url}");
    }

    Ok(())
}

#[laravel::test]
async fn see_all_sends_back_only_a_known_show_value(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    for n in 1..=3 {
        p.dana_mentions_ana(&format!("Note {n}")).await?;
    }

    let response = app
        .get("/alpha/notifications?show=%3Cscript%3E&per_page=25")
        .acting_as(&p.ana)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("filters.show"), Some(&Value::Null));
    assert_eq!(page.prop("notifications.total"), Some(&json!(3)));

    let response = app
        .get("/alpha/notifications?show=unread&per_page=25")
        .acting_as(&p.ana)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("filters.show"), Some(&json!("unread")));

    Ok(())
}

#[laravel::test]
async fn a_gone_record_opens_see_all(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let gone = Product::factory().create().await?;
    let id = gone.id;
    let sent = audit::transaction(async || {
        notifications::send(
            Some(&p.dana),
            p.ana.id,
            &p.alpha,
            NotificationKind::Mentioned,
            &Target::Product(gone.clone()),
            NotificationData::default(),
        )
        .await
    })
    .await?;
    laravel::db::query!("DELETE FROM products WHERE id = {id}")
        .delete()
        .await?;

    app.get(format!("/beta/notifications/{}", sent.id))
        .acting_as(&p.ana)
        .await
        .assert_redirect_to("/beta/notifications");

    Ok(())
}
