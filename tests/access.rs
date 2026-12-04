mod support;

use std::sync::Mutex;

use app::models::{Group, User};
use laravel::testing::prelude::*;
use serde_json::json;
use support::{assert_cannot_reach, group, join, put_in_groups, two_companies};

/// The permissions React gets for `user` on the company's dashboard.
async fn permissions(app: &Application, user: &User, company: &str) -> Vec<String> {
    let seen = Mutex::new(Vec::new());
    app.get(format!("/{company}"))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("auth.permissions", |names: Vec<String>| {
            *seen.lock().unwrap() = names;
            true
        });
    seen.into_inner().unwrap()
}

fn has(names: &[String], permission: &str) -> bool {
    names.iter().any(|name| name == permission)
}

async fn group_ids(company: &app::models::Company, user: &User) -> laravel::Result<Vec<i64>> {
    Group::query()
        .filter(Group::company_id.eq(company.id))
        .has_where(Group::users, User::id.eq(user.id))
        .pluck(Group::id)
        .await
}

#[laravel::test]
async fn groups_add_up_and_a_new_group_applies_on_the_next_request(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_manager", "inventory_user"]).await?;

    let names = permissions(&app, &s.alpha_user, "alpha").await;
    assert!(has(&names, "quotations:confirm"));
    assert!(has(&names, "stock-levels:view"));
    assert!(!has(&names, "stock-movements:adjust"));

    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;

    let names = permissions(&app, &s.alpha_user, "alpha").await;
    assert!(has(&names, "stock-movements:adjust"));

    Ok(())
}

#[laravel::test]
async fn a_manager_has_everything_the_user_level_has(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = User::factory().create().await?;
    join(&s.alpha, &manager).await?;

    for (user_key, manager_key) in [
        ("inventory_user", "inventory_manager"),
        ("purchase_user", "purchase_manager"),
        ("sales_own", "sales_manager"),
    ] {
        put_in_groups(&s.alpha, &s.alpha_user, &[user_key]).await?;
        put_in_groups(&s.alpha, &manager, &[manager_key]).await?;

        let user_names = permissions(&app, &s.alpha_user, "alpha").await;
        let manager_names = permissions(&app, &manager, "alpha").await;
        for name in &user_names {
            assert!(has(&manager_names, name), "{manager_key} lacks {name}");
        }
        assert!(manager_names.len() > user_names.len());

        group(&s.alpha, user_key).await?.users().detach(&s.alpha_user).await?;
        group(&s.alpha, manager_key).await?.users().detach(&manager).await?;
    }

    Ok(())
}

#[laravel::test]
async fn groups_in_one_company_do_not_apply_in_another(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    join(&s.beta, &s.alpha_user).await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_manager"]).await?;
    put_in_groups(&s.beta, &s.alpha_user, &["inventory_user"]).await?;

    let alpha = permissions(&app, &s.alpha_user, "alpha").await;
    assert!(has(&alpha, "quotations:confirm"));
    assert!(!has(&alpha, "stock-movements:transfer"));

    let beta = permissions(&app, &s.alpha_user, "beta").await;
    assert!(!has(&beta, "quotations:confirm"));
    assert!(has(&beta, "stock-movements:transfer"));

    Ok(())
}

#[laravel::test]
async fn overrides_grant_and_deny_single_permissions(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = User::factory().create().await?;
    join(&s.alpha, &admin).await?;
    put_in_groups(&s.alpha, &admin, &["settings_admin"]).await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_own"]).await?;

    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "granted": ["stock-movements:adjust"], "denied": ["quotations:confirm"] }))
        .await
        .assert_redirect();

    let names = permissions(&app, &s.alpha_user, "alpha").await;
    assert!(has(&names, "stock-movements:adjust"));
    assert!(!has(&names, "quotations:confirm"));
    assert!(has(&names, "quotations:create"));

    app.get(format!("/alpha/settings/users/{}", s.alpha_user.id))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/users/Edit")
        .satisfies("effective", |rows: Vec<serde_json::Value>| {
            rows.iter()
                .any(|row| row["name"] == "quotations:create" && row["groups"] == json!(["Sales: User: own documents"]))
                && rows
                    .iter()
                    .any(|row| row["name"] == "quotations:confirm" && row["override"] == json!(false))
        });

    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "granted": ["nope:nope"] }))
        .await
        .assert_invalid(&["granted"]);

    Ok(())
}

#[laravel::test]
async fn the_access_rights_form_sets_the_users_groups(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;
    let member = User::factory().create().await?;
    join(&s.alpha, &member).await?;
    let sales = group(&s.alpha, "sales_all").await?;
    let viewer = group(&s.alpha, "viewer").await?;

    app.put(format!("/alpha/settings/users/{}/groups", member.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "group_ids": [sales.id, viewer.id] }))
        .await
        .assert_redirect();

    let mut ids = group_ids(&s.alpha, &member).await?;
    ids.sort();
    let mut expected = vec![sales.id, viewer.id];
    expected.sort();
    assert_eq!(ids, expected);

    app.put(format!("/alpha/settings/users/{}/groups", member.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "group_ids": [viewer.id] }))
        .await
        .assert_redirect();
    assert_eq!(group_ids(&s.alpha, &member).await?, vec![viewer.id]);

    Ok(())
}

#[laravel::test]
async fn removing_the_last_administrator_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;
    let admin_group = group(&s.alpha, "settings_admin").await?;

    app.put(format!("/alpha/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "group_ids": [] }))
        .await
        .assert_invalid(&["groups"]);

    app.delete(format!(
        "/alpha/settings/groups/{}/members/{}",
        admin_group.id, s.alpha_user.id
    ))
    .acting_as(&s.alpha_user)
    .json(json!({}))
    .await
    .assert_invalid(&["groups"]);

    app.post("/alpha/settings/group-assignments")
        .acting_as(&s.alpha_user)
        .json(json!({ "user_ids": [s.alpha_user.id], "group_id": admin_group.id, "action": "remove" }))
        .await
        .assert_invalid(&["groups"]);

    assert_eq!(group_ids(&s.alpha, &s.alpha_user).await?, vec![admin_group.id]);

    // With a second administrator, the first one can step down.
    let other = User::factory().create().await?;
    join(&s.alpha, &other).await?;
    put_in_groups(&s.alpha, &other, &["settings_admin"]).await?;

    app.put(format!("/alpha/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "group_ids": [] }))
        .await
        .assert_redirect();
    assert!(group_ids(&s.alpha, &s.alpha_user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_admin_in_one_company_cannot_change_another(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;
    let beta_admin = group(&s.beta, "settings_admin").await?;
    let beta_viewer = group(&s.beta, "viewer").await?;

    // Not a member of beta at all.
    app.put(format!("/beta/settings/users/{}/groups", s.beta_user.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "group_ids": [beta_admin.id] }))
        .await
        .assert_forbidden();

    // A member of beta, but without users:manage there.
    join(&s.beta, &s.alpha_user).await?;
    app.put(format!("/beta/settings/users/{}/groups", s.beta_user.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "group_ids": [beta_admin.id] }))
        .await
        .assert_forbidden();
    app.put(format!("/beta/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "group_ids": [beta_admin.id] }))
        .await
        .assert_forbidden();

    // Beta's users and groups can't be reached through alpha's URLs.
    assert_cannot_reach(
        &app,
        &s.alpha_user,
        &format!("/alpha/settings/users/{}", s.beta_user.id),
    )
    .await;
    assert_cannot_reach(
        &app,
        &s.alpha_user,
        &format!("/alpha/settings/groups/{}", beta_admin.id),
    )
    .await;
    app.put(format!("/alpha/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "group_ids": [beta_viewer.id] }))
        .await
        .assert_invalid(&["group_ids.0"]);

    assert!(group_ids(&s.beta, &s.alpha_user).await?.is_empty());
    assert!(group_ids(&s.beta, &s.beta_user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn admin_pages_need_their_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;

    for url in ["/alpha/settings/users", "/alpha/settings/groups"] {
        app.get(url).acting_as(&s.alpha_user).await.assert_forbidden();
    }

    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;

    app.get("/alpha/settings/users")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/users/Index")
        .has_count("users.0.groups", 2);
    app.get("/alpha/settings/groups")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/groups/Index")
        .has_count("groups", 9);

    Ok(())
}

#[laravel::test]
async fn admins_create_edit_and_delete_groups(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;
    let inventory_user = group(&s.alpha, "inventory_user").await?;

    app.post("/alpha/settings/groups")
        .acting_as(&s.alpha_user)
        .json(json!({
            "name": "Auditor",
            "app": null,
            "permissions": ["audit:view"],
            "implies": [inventory_user.id],
        }))
        .await
        .assert_redirect();

    let auditor = Group::query()
        .filter(Group::company_id.eq(s.alpha.id) & Group::name.eq("Auditor"))
        .first_or_fail()
        .await?;
    let member = User::factory().create().await?;
    join(&s.alpha, &member).await?;

    app.post(format!("/alpha/settings/groups/{}/members", auditor.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "user_id": member.id }))
        .await
        .assert_redirect();

    let names = permissions(&app, &member, "alpha").await;
    assert!(has(&names, "audit:view"));
    assert!(has(&names, "stock-levels:view"), "implied group's permissions apply");

    app.put(format!("/alpha/settings/groups/{}", auditor.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Auditor", "app": null, "permissions": [], "implies": [] }))
        .await
        .assert_redirect();
    assert!(permissions(&app, &member, "alpha").await.is_empty());

    // Same name in the same app is taken; default groups can't be deleted.
    app.post("/alpha/settings/groups")
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Auditor", "app": null }))
        .await
        .assert_invalid(&["name"]);
    app.delete(format!("/alpha/settings/groups/{}", inventory_user.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_invalid(&["group"]);

    app.delete(format!("/alpha/settings/groups/{}", auditor.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(Group::find(auditor.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn several_users_can_be_added_to_a_group_at_once(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;
    let one = User::factory().create().await?;
    let two = User::factory().create().await?;
    join(&s.alpha, &one).await?;
    join(&s.alpha, &two).await?;
    let viewer = group(&s.alpha, "viewer").await?;

    app.post("/alpha/settings/group-assignments")
        .acting_as(&s.alpha_user)
        .json(json!({ "user_ids": [one.id, two.id], "group_id": viewer.id, "action": "add" }))
        .await
        .assert_redirect();
    assert_eq!(group_ids(&s.alpha, &one).await?, vec![viewer.id]);
    assert_eq!(group_ids(&s.alpha, &two).await?, vec![viewer.id]);

    // Someone from another company can't be slipped in.
    app.post("/alpha/settings/group-assignments")
        .acting_as(&s.alpha_user)
        .json(json!({ "user_ids": [s.beta_user.id], "group_id": viewer.id, "action": "add" }))
        .await
        .assert_invalid(&["user_ids"]);

    app.post("/alpha/settings/group-assignments")
        .acting_as(&s.alpha_user)
        .json(json!({ "user_ids": [one.id, two.id], "group_id": viewer.id, "action": "remove" }))
        .await
        .assert_redirect();
    assert!(group_ids(&s.alpha, &one).await?.is_empty());

    Ok(())
}
