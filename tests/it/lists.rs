use crate::support;

use crate::support::{group, join, put_in_groups, two_companies};
use app::access;
use app::audit::{self, Record};
use app::models::{Company, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::Value;

async fn admin_of(company: &Company) -> laravel::Result<User> {
    let admin = create!(User::factory() { name: "Ada Admin", email: "ada@flux.test" }).await?;
    join(company, &admin).await?;
    put_in_groups(company, &admin, &[access::ADMINISTRATOR]).await?;
    Ok(admin)
}

async fn member(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(company, &user).await?;
    Ok(user)
}

/// A pagination URL, checked to be relative (it never carries the request's host), for `app.get`.
fn path_of(url: &str) -> String {
    assert!(url.starts_with("/alpha/"), "expected a relative URL, got {url}");
    url.to_owned()
}

fn names(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|row| row["name"].as_str().unwrap_or_default().to_owned())
        .collect()
}

// --- Users --------------------------------------------------------------------------------

#[laravel::test]
async fn the_users_list_needs_users_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;

    app.get("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    put_in_groups(&s.alpha, &s.alpha_user, &[access::ADMINISTRATOR]).await?;
    app.get("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/users/Index");

    Ok(())
}

#[laravel::test]
async fn the_users_list_searches_by_name_and_by_email(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    member(&s.alpha, "Ana Reyes", "ana@reyes.test").await?;
    member(&s.alpha, "Ben Cruz", "ben@cruz.test").await?;
    member(&s.beta, "Ana Beta", "ana@beta.test").await?;

    app.get("/alpha/settings/users?search=REYES")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("users.data", 1)
        .equals("users.data.0.name", "Ana Reyes")
        .equals("filters.search", "REYES");

    app.get("/alpha/settings/users?search=ben%40cruz")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("users.data", 1)
        .equals("users.data.0.email", "ben@cruz.test");

    // Another company's member never matches.
    app.get("/alpha/settings/users?search=ana")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .satisfies("users.data", |rows: Vec<Value>| names(&rows) == ["Ana Reyes"]);

    // `%` and `_` are matched literally, not as wildcards.
    app.get("/alpha/settings/users?search=%25")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("users.data", 0);

    Ok(())
}

#[laravel::test]
async fn the_users_list_filters_by_group(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let ana = member(&s.alpha, "Ana Reyes", "ana@reyes.test").await?;
    member(&s.alpha, "Ben Cruz", "ben@cruz.test").await?;
    put_in_groups(&s.alpha, &ana, &["inventory_user"]).await?;
    let inventory = group(&s.alpha, "inventory_user").await?;

    app.get(format!("/alpha/settings/users?group={}", inventory.id))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("users.data", |rows: Vec<Value>| names(&rows) == ["Ana Reyes"])
        .equals("filters.group", inventory.id);

    Ok(())
}

#[laravel::test]
async fn filtering_by_another_companys_group_shows_nobody(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    // The same person is in Beta's group, and a member of Alpha too.
    join(&s.alpha, &s.beta_user).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_user"]).await?;
    let beta_inventory = group(&s.beta, "inventory_user").await?;

    app.get(format!("/alpha/settings/users?group={}", beta_inventory.id))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("users.data", 0)
        // Beta's groups are never offered as filter options.
        .satisfies("groups", |groups: Vec<Value>| {
            groups.iter().all(|g| g["id"].as_i64() != Some(beta_inventory.id))
        });

    Ok(())
}

#[laravel::test]
async fn the_users_list_sorts_by_name_descending(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    member(&s.alpha, "Zed Zamora", "zed@flux.test").await?;
    member(&s.alpha, "Ana Reyes", "ana@reyes.test").await?;

    app.get("/alpha/settings/users?sort=-name")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .equals("users.data.0.name", "Zed Zamora")
        .equals("filters.sort", "-name");

    app.get("/alpha/settings/users?sort=name")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .equals("users.data.0.name", "Ada Admin");

    Ok(())
}

#[laravel::test]
async fn an_unknown_sort_or_bad_filter_still_renders_the_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    member(&s.alpha, "Zed Zamora", "zed@flux.test").await?;

    for url in [
        "/alpha/settings/users?sort=bogus",
        "/alpha/settings/users?sort=email%3B%20DROP%20TABLE%20users",
        "/alpha/settings/users?group=abc&page=-1",
        "/alpha/settings/users?page=999999",
    ] {
        app.get(url)
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .component("settings/users/Index");
    }

    // The bogus sort falls back to the default: by name, A first.
    app.get("/alpha/settings/users?sort=bogus")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .equals("users.data.0.name", "Ada Admin")
        .equals("filters.sort", Value::Null);

    Ok(())
}

#[laravel::test]
async fn page_two_of_the_users_list_keeps_the_filters(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let inventory = group(&s.alpha, "inventory_user").await?;
    for n in 0..51 {
        let user = member(&s.alpha, &format!("Pager {n:02}"), &format!("pager{n}@flux.test")).await?;
        put_in_groups(&s.alpha, &user, &["inventory_user"]).await?;
    }
    // In the group but not matching the search.
    let other = member(&s.alpha, "Someone Else", "else@flux.test").await?;
    put_in_groups(&s.alpha, &other, &["inventory_user"]).await?;

    let first = app
        .get(format!(
            "/alpha/settings/users?search=pager&group={}&sort=-name&bogus=1",
            inventory.id
        ))
        .acting_as(&admin)
        .await
        .assert_inertia();
    first
        .has_count("users.data", 50)
        .equals("users.total", 51)
        .equals("users.data.0.name", "Pager 50")
        .satisfies("users.next_page_url", |url: String| {
            url.contains("search=pager")
                && url.contains(&format!("group={}", inventory.id))
                && url.contains("sort=-name")
                && url.contains("page=2")
                && !url.contains("bogus")
        });
    let next = path_of(first.prop("users.next_page_url").and_then(|u| u.as_str()).unwrap());

    let second = app.get(next).acting_as(&admin).await.assert_inertia();
    second
        .has_count("users.data", 1)
        .equals("users.data.0.name", "Pager 00")
        .equals("users.next_page_url", Value::Null)
        .satisfies("users.prev_page_url", |url: String| {
            url.contains("search=pager") && url.contains(&format!("group={}", inventory.id))
        });

    Ok(())
}

#[laravel::test]
async fn the_users_list_keeps_its_groups_and_pending_invitations(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let _mail = laravel::mail::fake();
    app.post("/alpha/settings/users")
        .acting_as(&admin)
        .from("/alpha/settings/users")
        .form([("email", "new@flux.test")])
        .await
        .assert_redirect_back_without_errors();

    app.get("/alpha/settings/users?search=ada")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("users.data.0.groups", 1)
        .equals("users.data.0.groups.0.fullName", "Settings: Administrator")
        .has_count("invitations", 1)
        .equals("invitations.0.email", "new@flux.test")
        .equals("canManage", true);

    Ok(())
}

// --- Groups -------------------------------------------------------------------------------

#[laravel::test]
async fn the_groups_list_searches_and_filters_by_app(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    app.get("/alpha/settings/groups?search=manag")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/groups/Index")
        .satisfies("groups.data", |rows: Vec<Value>| {
            !rows.is_empty() && rows.iter().all(|g| g["name"] == "Manager")
        })
        .equals("filters.search", "manag");

    app.get("/alpha/settings/groups?app=sales")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("groups.data", 3)
        .satisfies("groups.data", |rows: Vec<Value>| {
            rows.iter().all(|g| g["app"] == "sales")
        })
        .equals("filters.app", "sales");

    app.get("/alpha/settings/groups?app=sales&search=manager")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("groups.data", 1)
        .equals("groups.data.0.fullName", "Sales: Manager");

    // An unknown app is ignored, and every group shows; Beta's never do.
    app.get("/alpha/settings/groups?app=bogus")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("groups.data", access::DEFAULT_GROUPS.len())
        .equals("filters.app", Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_groups_list_counts_members_and_permissions(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    app.get("/alpha/settings/groups?search=administrator")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("groups.data", 1)
        .equals("groups.data.0.memberCount", 1)
        .satisfies("groups.data.0.permissionCount", |count: u64| count > 0);

    Ok(())
}

#[laravel::test]
async fn the_groups_list_needs_roles_manage_and_stays_in_its_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    app.get("/alpha/settings/groups")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    let admin = admin_of(&s.alpha).await?;
    support::assert_cannot_reach(&app, &admin, "/beta/settings/groups?app=sales").await;

    Ok(())
}

// --- Audit log ----------------------------------------------------------------------------

#[laravel::test]
async fn the_audit_log_filters_still_work(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    for (event, label) in [("test.one", "First"), ("test.two", "Second")] {
        audit::change(
            Record::new("company", s.alpha.id, label, Some(s.alpha.id)),
            event,
            "Name",
            None,
            Some(label.into()),
        )
        .await?;
    }
    audit::change(
        Record::new("company", s.beta.id, "Beta entry", Some(s.beta.id)),
        "test.one",
        "Name",
        None,
        Some("Beta".into()),
    )
    .await?;

    app.get("/alpha/settings/audit?event=test.one&record_type=company")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("entries.data", 1)
        .equals("entries.data.0.recordLabel", "First")
        .equals("filters.event", "test.one")
        .equals("filters.record_type", "company");

    Ok(())
}

// --- Tester: edge cases, permissions and isolation ------------------------------------------

#[laravel::test]
async fn search_matches_underscores_backslashes_and_quotes_literally(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    member(&s.alpha, "Under_score", "under@flux.test").await?;
    member(&s.alpha, "O'Brien", "obrien@flux.test").await?;

    for (search, expected) in [
        // `_` is a single-character wildcard in LIKE: unescaped it would match everyone.
        ("_", vec!["Under_score"]),
        ("%5C", vec![]),
        ("%5C%5C", vec![]),
        ("O%27Brien", vec!["O'Brien"]),
        ("%27%20OR%201%3D1%20--", vec![]),
    ] {
        app.get(format!("/alpha/settings/users?search={search}"))
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .satisfies("users.data", |rows: Vec<Value>| names(&rows) == expected);
    }

    // The same on the Groups list.
    for search in ["_", "%25", "%5C"] {
        app.get(format!("/alpha/settings/groups?search={search}"))
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .has_count("groups.data", 0);
    }

    Ok(())
}

#[laravel::test]
async fn a_search_over_100_characters_is_ignored_not_an_error(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let long = "a".repeat(101);

    app.get(format!("/alpha/settings/users?search={long}&sort=-name"))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/users/Index")
        .equals("filters.search", Value::Null)
        .equals("filters.sort", "-name");
    app.get(format!("/alpha/settings/groups?search={long}"))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("groups.data", access::DEFAULT_GROUPS.len());

    Ok(())
}

#[laravel::test]
async fn out_of_range_and_mistyped_list_params_render_the_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    for url in [
        "/alpha/settings/users?group=99999999999999999999",
        "/alpha/settings/users?group=-1",
        "/alpha/settings/users?group=1.5&search=",
        "/alpha/settings/users?page=0",
        "/alpha/settings/users?page=99999999999999999999",
        "/alpha/settings/users?sort[]=name",
        "/alpha/settings/users?search[]=a",
        "/alpha/settings/groups?page=-5&app=",
        "/alpha/settings/groups?app[]=sales",
        "/alpha/settings/groups?page=abc",
    ] {
        let response = app.get(url).acting_as(&admin).await;
        assert_eq!(response.status().as_u16(), 200, "{url}");
    }

    // An unknown group id in this company shows nobody (not everybody).
    app.get("/alpha/settings/users?group=99999999")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("users.data", 0)
        .equals("filters.group", 99_999_999);

    Ok(())
}

#[laravel::test]
async fn a_list_without_filters_links_page_two_without_empty_params(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    for n in 0..50 {
        member(&s.alpha, &format!("Pager {n:02}"), &format!("pager{n}@flux.test")).await?;
    }

    let first = app
        .get("/alpha/settings/users")
        .acting_as(&admin)
        .await
        .assert_inertia();
    first
        .has_count("users.data", 50)
        .satisfies("users.next_page_url", |url: String| {
            url.ends_with("/alpha/settings/users?page=2")
        });
    let next = path_of(first.prop("users.next_page_url").and_then(|u| u.as_str()).unwrap());

    // Page 2 holds the rest (52 members with the admin and two_companies' member): nobody is
    // skipped or repeated across pages.
    let second = app.get(next).acting_as(&admin).await.assert_inertia();
    second.has_count("users.data", 2);
    let mut ids: Vec<i64> = [&first, &second]
        .iter()
        .flat_map(|page| {
            page.prop("users.data")
                .and_then(|rows| rows.as_array())
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|row| row["id"].as_i64())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 52);

    Ok(())
}

#[laravel::test]
async fn page_two_of_the_groups_list_keeps_the_filters(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    for n in 0..51 {
        create!(app::models::Group {
            company_id: s.alpha.id,
            name: format!("Team {n:02}"),
            app: Some("sales".to_owned()),
        })
        .await?;
    }

    let first = app
        .get("/alpha/settings/groups?search=team&app=sales")
        .acting_as(&admin)
        .await
        .assert_inertia();
    first
        .has_count("groups.data", 50)
        .satisfies("groups.next_page_url", |url: String| {
            url.contains("search=team") && url.contains("app=sales") && url.contains("page=2")
        });
    let next = path_of(first.prop("groups.next_page_url").and_then(|u| u.as_str()).unwrap());

    app.get(next)
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("groups.data", 1)
        .equals("filters.search", "team")
        .equals("filters.app", "sales");

    Ok(())
}

#[laravel::test]
async fn filtering_betas_users_by_an_alpha_group_shows_nobody(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let beta_admin = admin_of(&s.beta).await?;
    // beta_user is also in Alpha, in Alpha's Administrator group.
    join(&s.alpha, &s.beta_user).await?;
    put_in_groups(&s.alpha, &s.beta_user, &[access::ADMINISTRATOR]).await?;
    let alpha_admin_group = group(&s.alpha, access::ADMINISTRATOR).await?;

    app.get(format!("/beta/settings/users?group={}", alpha_admin_group.id))
        .acting_as(&beta_admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("users.data", 0);

    // And Beta's own Administrator group lists only Beta's admins.
    let beta_admin_group = group(&s.beta, access::ADMINISTRATOR).await?;
    app.get(format!("/beta/settings/users?group={}", beta_admin_group.id))
        .acting_as(&beta_admin)
        .await
        .assert_inertia()
        .satisfies("users.data", |rows: Vec<Value>| names(&rows) == ["Ada Admin"]);

    Ok(())
}

#[laravel::test]
async fn the_lists_refuse_members_without_their_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Like the seeded carl and dana: members with no Settings access.
    let carl = member(&s.alpha, "Carl", "carl@example.test").await?;
    put_in_groups(&s.alpha, &carl, &["sales_all", "inventory_user"]).await?;
    let dana = member(&s.alpha, "Dana", "dana@example.test").await?;
    put_in_groups(&s.alpha, &dana, &["inventory_manager", "purchase_user"]).await?;

    for user in [&carl, &dana] {
        for url in [
            "/alpha/settings/users",
            "/alpha/settings/users?search=a&group=1&sort=-name",
            "/alpha/settings/groups",
            "/alpha/settings/groups?app=sales",
            "/alpha/settings/audit",
        ] {
            app.get(url)
                .acting_as(user)
                .await
                .assert_forbidden()
                .assert_inertia()
                .component("Error");
        }
    }

    Ok(())
}

#[laravel::test]
async fn a_super_admin_opens_every_list_without_being_a_member(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let root = create!(User::factory() { name: "Root", is_super_admin: true }).await?;

    for (url, component) in [
        ("/beta/settings/users?search=a&sort=-name", "settings/users/Index"),
        ("/beta/settings/groups?app=sales", "settings/groups/Index"),
        ("/beta/settings/audit", "settings/audit/Index"),
    ] {
        app.get(url)
            .acting_as(&root)
            .await
            .assert_ok()
            .assert_inertia()
            .component(component);
    }

    app.get("/beta/settings/users")
        .acting_as(&root)
        .await
        .assert_inertia()
        .satisfies("users.data", |rows: Vec<Value>| {
            rows.len() == 1 && rows[0]["email"] == s.beta_user.email.as_str()
        });

    Ok(())
}

// --- Fix round: pagination links, group search and order --------------------------------------

#[laravel::test]
async fn pagination_links_are_relative_whatever_the_host(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    for n in 0..51 {
        member(&s.alpha, &format!("Pager {n:02}"), &format!("pager{n}@flux.test")).await?;
        create!(app::models::Group {
            company_id: s.alpha.id,
            name: format!("Team {n:02}"),
            app: Some("sales".to_owned()),
        })
        .await?;
    }
    for n in 0..51 {
        audit::change(
            Record::new("company", s.alpha.id, format!("Entry {n}"), Some(s.alpha.id)),
            "test.page",
            "Name",
            None,
            Some("x".into()),
        )
        .await?;
    }

    for (url, prop) in [
        ("/alpha/settings/users?search=pager", "users.next_page_url"),
        ("/alpha/settings/groups?search=team", "groups.next_page_url"),
        ("/alpha/settings/audit?event=test.page", "entries.next_page_url"),
    ] {
        app.get(url)
            .acting_as(&admin)
            .header("host", "evil.test")
            .await
            .assert_ok()
            .assert_inertia()
            .satisfies(prop, |next: String| {
                next.starts_with("/alpha/settings/") && !next.contains("evil.test")
            });
    }

    Ok(())
}

#[laravel::test]
async fn searching_groups_by_app_name_finds_that_apps_groups(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    // The list shows "Sales: Manager", so "sales" (any case) finds every Sales group.
    app.get("/alpha/settings/groups?search=SALES")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("groups.data", 3)
        .satisfies("groups.data", |rows: Vec<Value>| {
            rows.iter().all(|g| g["app"] == "sales")
        });

    // A search still matches the group's own name, in any app.
    app.get("/alpha/settings/groups?search=administrator")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("groups.data", 1);

    Ok(())
}

#[laravel::test]
async fn the_groups_list_sorts_like_the_group_forms(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    create!(app::models::Group {
        company_id: s.alpha.id,
        name: "Outside any app",
        app: None,
    })
    .await?;

    let expected: Vec<i64> = app::http::handlers::settings::company_groups(s.alpha.id)
        .await?
        .iter()
        .map(|g| g.id)
        .collect();

    app.get("/alpha/settings/groups")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .satisfies("groups.data", |rows: Vec<Value>| {
            rows.iter().filter_map(|g| g["id"].as_i64()).collect::<Vec<_>>() == expected
        })
        // Groups outside an app come last.
        .equals(&format!("groups.data.{}.app", expected.len() - 1), Value::Null);

    Ok(())
}

// --- Sprint 6: numbered pages, page size and Group by -----------------------------------------

/// Adds `count` members named `Pager 000`, `Pager 001`, .. to the company.
async fn pagers(company: &Company, count: usize) -> laravel::Result<()> {
    for n in 0..count {
        member(company, &format!("Pager {n:03}"), &format!("pager{n}@flux.test")).await?;
    }
    Ok(())
}

/// Adds `count` Sales groups named `Team 00`, `Team 01`, .. to the company.
async fn teams(company: &Company, count: usize) -> laravel::Result<()> {
    for n in 0..count {
        create!(app::models::Group {
            company_id: company.id,
            name: format!("Team {n:02}"),
            app: Some("sales".to_owned()),
        })
        .await?;
    }
    Ok(())
}

/// Every URL a numbered page links to: first, last, previous, next and each page link.
fn page_urls(page: &Value) -> Vec<String> {
    let mut urls: Vec<String> = ["first_page_url", "last_page_url", "prev_page_url", "next_page_url"]
        .iter()
        .filter_map(|key| page[*key].as_str().map(str::to_owned))
        .collect();
    urls.extend(
        page["links"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|link| link["url"].as_str().map(str::to_owned)),
    );
    urls
}

/// The page numbers among a page's links, without the leading Previous and trailing Next.
fn page_numbers(page: &Value) -> Vec<Option<u64>> {
    let links = page["links"].as_array().cloned().unwrap_or_default();
    links[1..links.len() - 1]
        .iter()
        .map(|link| link["page"].as_u64().filter(|_| !link["url"].is_null()))
        .collect()
}

fn headers(groups: &[Value]) -> Vec<(String, String, u64)> {
    groups
        .iter()
        .map(|g| {
            (
                g["key"].as_str().unwrap_or_default().to_owned(),
                g["label"].as_str().unwrap_or_default().to_owned(),
                g["count"].as_u64().unwrap_or_default(),
            )
        })
        .collect()
}

#[laravel::test]
async fn per_page_takes_25_50_or_100_and_falls_back_to_50(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    // 101 pagers, the admin and two_companies' member: 103 in all.
    pagers(&s.alpha, 101).await?;

    for (per_page, rows) in [("25", 25), ("50", 50), ("100", 100)] {
        app.get(format!("/alpha/settings/users?per_page={per_page}"))
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .has_count("users.data", rows)
            .equals("users.per_page", rows)
            .equals("users.total", 103)
            .equals("filters.per_page", rows);
    }

    for per_page in ["7", "abc", "-25", "1000", ""] {
        app.get(format!("/alpha/settings/users?per_page={per_page}&sort=-name"))
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .has_count("users.data", 50)
            .equals("users.per_page", 50)
            .equals("filters.per_page", Value::Null)
            // The bad page size is dropped from the links, the rest is kept.
            .satisfies("users.next_page_url", |url: String| {
                url.contains("sort=-name") && !url.contains("per_page")
            });
    }

    teams(&s.alpha, 30).await?;
    let total = access::DEFAULT_GROUPS.len() + 30;
    app.get("/alpha/settings/groups?per_page=25")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("groups.data", 25)
        .equals("groups.total", total);
    app.get("/alpha/settings/groups?per_page=7")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("groups.data", total)
        .equals("groups.per_page", 50)
        .equals("filters.per_page", Value::Null);

    Ok(())
}

#[laravel::test]
async fn users_and_groups_show_the_total_and_page_numbers(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    pagers(&s.alpha, 58).await?;
    teams(&s.alpha, 60).await?;

    // 60 members at 25 a page: pages 1, 2 and 3.
    let page = app
        .get("/alpha/settings/users?per_page=25&page=2")
        .acting_as(&admin)
        .await
        .assert_inertia();
    page.equals("users.total", 60)
        .equals("users.last_page", 3)
        .equals("users.current_page", 2)
        .equals("users.from", 26)
        .equals("users.to", 50);
    let users = page.prop("users").cloned().unwrap();
    assert_eq!(page_numbers(&users), [Some(1), Some(2), Some(3)]);
    let active: Vec<u64> = users["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|link| link["active"] == true)
        .filter_map(|link| link["page"].as_u64())
        .collect();
    assert_eq!(active, [2]);

    let groups_total = access::DEFAULT_GROUPS.len() as u64 + 60;
    let page = app
        .get("/alpha/settings/groups?per_page=25")
        .acting_as(&admin)
        .await
        .assert_inertia();
    page.equals("groups.total", groups_total)
        .equals("groups.last_page", groups_total.div_ceil(25));
    let groups = page.prop("groups").cloned().unwrap();
    assert_eq!(
        page_numbers(&groups),
        (1..=groups_total.div_ceil(25)).map(Some).collect::<Vec<_>>()
    );

    Ok(())
}

#[laravel::test]
async fn page_numbers_show_one_page_each_side_with_gaps(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    // 260 groups at 25 a page: 11 pages, enough for the "…" gaps.
    teams(&s.alpha, 260 - access::DEFAULT_GROUPS.len()).await?;

    let page = app
        .get("/alpha/settings/groups?per_page=25&page=6")
        .acting_as(&admin)
        .await
        .assert_inertia();
    let groups = page.prop("groups").cloned().unwrap();
    assert_eq!(groups["last_page"], 11);
    assert_eq!(
        page_numbers(&groups),
        [
            Some(1),
            Some(2),
            None,
            Some(5),
            Some(6),
            Some(7),
            None,
            Some(10),
            Some(11)
        ]
    );

    Ok(())
}

#[laravel::test]
async fn page_links_keep_the_search_filters_sort_and_page_size_and_stay_relative(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let inventory = group(&s.alpha, "inventory_user").await?;
    for n in 0..60 {
        let user = member(&s.alpha, &format!("Pager {n:03}"), &format!("pager{n}@flux.test")).await?;
        put_in_groups(&s.alpha, &user, &["inventory_user"]).await?;
    }
    teams(&s.alpha, 60).await?;

    let page = app
        .get(format!(
            "/alpha/settings/users?search=pager&group={}&sort=-name&per_page=25&page=2",
            inventory.id
        ))
        .acting_as(&admin)
        .header("host", "evil.test")
        .await
        .assert_inertia();
    page.equals("users.total", 60).equals("users.data.0.name", "Pager 034");
    let urls = page_urls(page.prop("users").unwrap());
    assert!(urls.len() > 4);
    for url in &urls {
        assert!(url.starts_with("/alpha/settings/users?"), "not relative: {url}");
        for part in [
            "search=pager",
            &format!("group={}", inventory.id),
            "sort=-name",
            "per_page=25",
            "page=",
        ] {
            assert!(url.contains(part), "{url} lacks {part}");
        }
    }
    // A link opens the page it names, with the same filters.
    let last = path_of(page.prop("users.last_page_url").and_then(|u| u.as_str()).unwrap());
    app.get(last)
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("users.data", 10)
        .equals("filters.search", "pager")
        .equals("filters.per_page", 25);

    let page = app
        .get("/alpha/settings/groups?search=team&app=sales&group_by=app&per_page=25")
        .acting_as(&admin)
        .header("host", "evil.test")
        .await
        .assert_inertia();
    let urls = page_urls(page.prop("groups").unwrap());
    assert!(urls.len() > 4);
    for url in &urls {
        assert!(url.starts_with("/alpha/settings/groups?"), "not relative: {url}");
        for part in ["search=team", "app=sales", "group_by=app", "per_page=25", "page="] {
            assert!(url.contains(part), "{url} lacks {part}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn the_last_page_has_the_rest_and_a_page_past_the_end_has_none(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    pagers(&s.alpha, 58).await?;

    app.get("/alpha/settings/users?per_page=25&page=3")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("users.data", 10)
        .equals("users.next_page_url", Value::Null)
        .equals("users.total", 60);

    app.get("/alpha/settings/users?per_page=25&page=9")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("users.data", 0)
        .equals("users.total", 60)
        .equals("users.last_page", 3);

    Ok(())
}

#[laravel::test]
async fn alphas_users_total_counts_only_alphas_members(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    member(&s.alpha, "Ana Reyes", "ana@reyes.test").await?;
    for n in 0..5 {
        member(&s.beta, &format!("Beta {n}"), &format!("beta{n}@flux.test")).await?;
    }
    // Someone in both companies counts once in each.
    join(&s.alpha, &s.beta_user).await?;

    app.get("/alpha/settings/users?per_page=25")
        .acting_as(&admin)
        .await
        .assert_inertia()
        // Ada, Mia, Ana and Bea.
        .equals("users.total", 4)
        .has_count("users.data", 4);

    let beta_admin = create!(User::factory() { name: "Bob Admin", email: "bob@flux.test" }).await?;
    join(&s.beta, &beta_admin).await?;
    put_in_groups(&s.beta, &beta_admin, &[access::ADMINISTRATOR]).await?;
    app.get("/beta/settings/users")
        .acting_as(&beta_admin)
        .await
        .assert_inertia()
        // Bea, the five Beta members and Bob.
        .equals("users.total", 7);

    support::assert_cannot_reach(&app, &admin, "/beta/settings/users?per_page=25").await;

    Ok(())
}

#[laravel::test]
async fn groups_grouped_by_app_carry_headers_with_counts(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    create!(app::models::Group {
        company_id: s.alpha.id,
        name: "Outside any app",
        app: None,
    })
    .await?;
    // Beta's extra groups never count in Alpha's headers.
    teams(&s.beta, 4).await?;

    let count = |app: Option<access::App>| access::DEFAULT_GROUPS.iter().filter(|g| g.app == app).count() as u64;
    let page = app
        .get("/alpha/settings/groups?group_by=app")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    page.equals("filters.group_by", "app");
    let groups = page.prop("groupHeaders").and_then(|g| g.as_array()).cloned().unwrap();
    assert_eq!(
        headers(&groups),
        [
            (
                "inventory".to_owned(),
                "Inventory".to_owned(),
                count(Some(access::App::Inventory))
            ),
            (
                "purchase".to_owned(),
                "Purchase".to_owned(),
                count(Some(access::App::Purchase))
            ),
            ("sales".to_owned(), "Sales".to_owned(), count(Some(access::App::Sales))),
            (
                "settings".to_owned(),
                "Settings".to_owned(),
                count(Some(access::App::Settings))
            ),
            ("none".to_owned(), "No app".to_owned(), count(None) + 1),
        ]
    );
    let total: u64 = headers(&groups).iter().map(|(_, _, n)| n).sum();
    page.equals("groups.total", total);

    // Each row names its group, and the rows come in the headers' order.
    let rows = page.prop("groups.data").and_then(|d| d.as_array()).cloned().unwrap();
    let mut keys: Vec<String> = rows
        .iter()
        .map(|row| row["groupKey"].as_str().unwrap().to_owned())
        .collect();
    for row in &rows {
        let expected = row["app"].as_str().unwrap_or("none");
        assert_eq!(row["groupKey"], expected);
    }
    keys.dedup();
    assert_eq!(
        keys,
        headers(&groups).into_iter().map(|(k, _, _)| k).collect::<Vec<_>>()
    );

    // The counts follow the search.
    app.get("/alpha/settings/groups?group_by=app&search=manager")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .satisfies("groupHeaders", |groups: Vec<Value>| {
            headers(&groups).iter().all(|(_, _, n)| *n == 1)
                && headers(&groups).iter().map(|(k, _, _)| k.as_str()).collect::<Vec<_>>()
                    == ["inventory", "purchase", "sales"]
        });

    Ok(())
}

#[laravel::test]
async fn a_group_running_onto_page_two_shows_its_header_on_both(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    teams(&s.alpha, 30).await?;
    let sales = 30
        + access::DEFAULT_GROUPS
            .iter()
            .filter(|g| g.app == Some(access::App::Sales))
            .count() as u64;

    let sales_header = |groups: Vec<Value>| -> Option<u64> {
        headers(&groups)
            .into_iter()
            .find(|(key, _, _)| key == "sales")
            .map(|(_, _, n)| n)
    };
    for page in [1, 2] {
        app.get(format!("/alpha/settings/groups?group_by=app&per_page=25&page={page}"))
            .acting_as(&admin)
            .await
            .assert_inertia()
            .satisfies("groupHeaders", |groups: Vec<Value>| sales_header(groups) == Some(sales));
    }
    // Page 2 lists only the groups on it: no Inventory or Purchase header there.
    app.get("/alpha/settings/groups?group_by=app&per_page=25&page=2")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .satisfies("groupHeaders", |groups: Vec<Value>| {
            headers(&groups)
                .iter()
                .all(|(key, _, _)| key != "inventory" && key != "purchase")
        });

    Ok(())
}

#[laravel::test]
async fn an_unknown_group_by_gives_an_ungrouped_list(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    for url in [
        "/alpha/settings/groups?group_by=bogus",
        "/alpha/settings/groups?group_by=name",
        "/alpha/settings/groups?group_by[]=app",
        "/alpha/settings/groups",
    ] {
        app.get(url)
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .has_count("groupHeaders", 0)
            .has_count("groups.data", access::DEFAULT_GROUPS.len())
            .equals("filters.group_by", Value::Null)
            // Rows carry a group key only when the list is grouped.
            .satisfies("groups.data", |rows: Vec<Value>| {
                rows.iter().all(|row| row.get("groupKey").is_none())
            });
    }

    Ok(())
}

#[laravel::test]
async fn grouping_and_page_size_still_need_roles_manage(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    for url in [
        "/alpha/settings/groups?group_by=app&per_page=25",
        "/alpha/settings/users?per_page=100",
    ] {
        app.get(url).acting_as(&s.alpha_user).await.assert_forbidden();
    }

    let admin = admin_of(&s.alpha).await?;
    support::assert_cannot_reach(&app, &admin, "/beta/settings/groups?group_by=app").await;

    Ok(())
}

#[laravel::test]
async fn the_audit_log_still_pages_by_cursor(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    for n in 0..51 {
        audit::change(
            Record::new("company", s.alpha.id, format!("Entry {n}"), Some(s.alpha.id)),
            "test.page",
            "Name",
            None,
            Some("x".into()),
        )
        .await?;
    }

    app.get("/alpha/settings/audit?event=test.page&per_page=25")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("entries.data", 50)
        .missing("entries.total")
        .missing("entries.links")
        .satisfies("entries.next_page_url", |url: String| url.contains("cursor="));

    Ok(())
}

// --- Tester: Sprint 6 crafted params and filters on Users and Groups -------------------------

#[laravel::test]
async fn crafted_page_params_render_users_and_groups(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    pagers(&s.alpha, 30).await?;

    for url in [
        "/alpha/settings/users?per_page=1000000",
        "/alpha/settings/users?per_page[]=100",
        "/alpha/settings/users?page=9223372036854775807",
        "/alpha/settings/users?page=18446744073709551615&per_page=100",
        "/alpha/settings/users?search=%C3%91and%C3%BA&per_page=25",
        "/alpha/settings/groups?group_by=app%27%3B%20drop%20table%20groups%3B--",
        "/alpha/settings/groups?group_by=APP",
        "/alpha/settings/groups?page=9223372036854775807&group_by=app",
        "/alpha/settings/groups?per_page=1000000&group_by=app",
    ] {
        let response = app.get(url).acting_as(&admin).await;
        assert_eq!(response.status().as_u16(), 200, "{url}");
    }

    app.get("/alpha/settings/users?per_page=1000000")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("users.data", 32)
        .equals("users.per_page", 50);
    app.get("/alpha/settings/groups?group_by=app%27%3B%20drop%20table%20groups%3B--")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("groupHeaders", 0)
        .has_count("groups.data", access::DEFAULT_GROUPS.len());
    // A grouped page past the end: no rows, no headers, the real total.
    app.get("/alpha/settings/groups?group_by=app&page=9")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("groups.data", 0)
        .has_count("groupHeaders", 0)
        .equals("groups.total", access::DEFAULT_GROUPS.len());

    Ok(())
}

#[laravel::test]
async fn grouping_groups_by_app_keeps_the_app_filter_and_betas_counts_stay_betas(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    teams(&s.alpha, 3).await?;
    teams(&s.beta, 7).await?;
    let sales = access::DEFAULT_GROUPS
        .iter()
        .filter(|g| g.app == Some(access::App::Sales))
        .count() as u64;

    app.get("/alpha/settings/groups?group_by=app&app=sales")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .satisfies("groupHeaders", |groups: Vec<Value>| {
            headers(&groups) == [("sales".to_owned(), "Sales".to_owned(), sales + 3)]
        })
        .equals("groups.total", sales + 3);

    let beta_admin = create!(User::factory() { name: "Ben Admin", email: "benadmin@flux.test" }).await?;
    join(&s.beta, &beta_admin).await?;
    put_in_groups(&s.beta, &beta_admin, &[access::ADMINISTRATOR]).await?;
    app.get("/beta/settings/groups?group_by=app&app=sales")
        .acting_as(&beta_admin)
        .await
        .assert_inertia()
        .satisfies("groupHeaders", |groups: Vec<Value>| {
            headers(&groups) == [("sales".to_owned(), "Sales".to_owned(), sales + 7)]
        });
    support::assert_cannot_reach(&app, &beta_admin, "/alpha/settings/groups?group_by=app").await;
    support::assert_cannot_reach(&app, &beta_admin, "/alpha/settings/users?per_page=25&page=2").await;

    Ok(())
}
