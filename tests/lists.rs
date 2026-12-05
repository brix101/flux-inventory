mod support;

use app::access;
use app::audit::{self, Record};
use app::models::{Company, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{group, join, put_in_groups, two_companies};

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
        .missing("users.total")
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
