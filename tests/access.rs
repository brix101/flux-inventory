mod support;

use std::sync::Mutex;

use app::models::{Company, Group, GroupPermission, GroupUser, User};
use laravel::model::{create, joined};
use laravel::testing::prelude::*;
use serde_json::json;
use support::{assert_cannot_reach, group, join, put_in_groups, two_companies};

/// The permissions React gets for `user` on the company's dashboard.
async fn permissions(app: &Application, user: &User, company: &str) -> Vec<String> {
    let seen = Mutex::new(Vec::new());
    app.get(format!("/{company}/dashboard"))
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
    put_in_groups(&s.alpha, &admin, &["settings_admin", "inventory_manager"]).await?;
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
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin", "viewer", "sales_all"]).await?;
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
        .has_count("users.data.0.groups", 2);
    app.get("/alpha/settings/groups")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/groups/Index")
        .has_count("groups.data", 9);

    Ok(())
}

#[laravel::test]
async fn admins_create_edit_and_delete_groups(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin", "inventory_user"]).await?;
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
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin", "viewer"]).await?;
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

/// A group in `company` with exactly these permissions, and `user` in it.
async fn custom_group(company: &Company, name: &str, permissions: &[&str], user: &User) -> laravel::Result<Group> {
    let group = create!(Group {
        company_id: company.id,
        name: name,
        level: 0,
    })
    .await?;
    for permission in permissions {
        create!(GroupPermission {
            group_id: group.id,
            permission: *permission,
        })
        .await?;
    }
    group
        .users()
        .attach((user, joined!(GroupUser { company_id: company.id })))
        .await?;
    Ok(group)
}

/// A member of alpha who may manage users, but holds nothing else.
async fn user_manager(company: &Company) -> laravel::Result<User> {
    let manager = User::factory().create().await?;
    join(company, &manager).await?;
    custom_group(company, "User managers", &["users:view", "users:manage"], &manager).await?;
    Ok(manager)
}

#[laravel::test]
async fn overrides_cannot_grant_what_the_editor_lacks(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;
    let manager = user_manager(&s.alpha).await?;

    for target in [&manager, &s.alpha_user] {
        app.put(format!("/alpha/settings/users/{}/overrides", target.id))
            .acting_as(&manager)
            .json(json!({ "granted": ["stock-movements:adjust"], "denied": [] }))
            .await
            .assert_invalid(&["granted"]);
    }
    assert!(!has(
        &permissions(&app, &manager, "alpha").await,
        "stock-movements:adjust"
    ));

    // Granting what the editor holds, and denying anything, is fine.
    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&manager)
        .json(json!({ "granted": ["users:view"], "denied": ["audit:view"] }))
        .await
        .assert_redirect();
    let names = permissions(&app, &s.alpha_user, "alpha").await;
    assert!(!has(&names, "audit:view"));

    // A grant someone else gave stays when the editor saves other changes.
    let admin = User::factory().super_admin().create().await?;
    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "granted": ["stock-movements:adjust"], "denied": [] }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&manager)
        .json(json!({ "granted": ["stock-movements:adjust"], "denied": ["quotations:confirm"] }))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn nobody_can_be_put_in_a_group_that_gives_more_than_the_editor_has(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin", "viewer"]).await?;
    let manager = user_manager(&s.alpha).await?;
    let admin_group = group(&s.alpha, "settings_admin").await?;
    let sales_manager = group(&s.alpha, "sales_manager").await?;
    let viewer = group(&s.alpha, "viewer").await?;
    let other = User::factory().create().await?;
    join(&s.alpha, &other).await?;
    let manager_groups = group_ids(&s.alpha, &manager).await?;

    for target in [&manager, &other] {
        let mut ids = group_ids(&s.alpha, target).await?;
        ids.push(admin_group.id);
        app.put(format!("/alpha/settings/users/{}/groups", target.id))
            .acting_as(&manager)
            .json(json!({ "group_ids": ids }))
            .await
            .assert_invalid(&["group_ids"]);

        app.post("/alpha/settings/group-assignments")
            .acting_as(&manager)
            .json(json!({ "user_ids": [target.id], "group_id": admin_group.id, "action": "add" }))
            .await
            .assert_invalid(&["group_id"]);

        app.post(format!("/alpha/settings/groups/{}/members", admin_group.id))
            .acting_as(&manager)
            .json(json!({ "user_id": target.id }))
            .await
            .assert_invalid(&["user_id"]);
    }
    assert_eq!(group_ids(&s.alpha, &manager).await?, manager_groups);
    assert!(group_ids(&s.alpha, &other).await?.is_empty());

    // An implied group counts: Sales Manager gives Sales User's permissions too.
    let sales_lead = User::factory().create().await?;
    join(&s.alpha, &sales_lead).await?;
    custom_group(
        &s.alpha,
        "Sales leads",
        &[
            "users:manage",
            "customers:delete",
            "pricelists:create",
            "pricelists:edit",
            "pricelists:delete",
            "quotations:delete",
        ],
        &sales_lead,
    )
    .await?;
    app.post(format!("/alpha/settings/groups/{}/members", sales_manager.id))
        .acting_as(&sales_lead)
        .json(json!({ "user_id": other.id }))
        .await
        .assert_invalid(&["user_id"]);

    // Removing is always allowed (while an Administrator is left).
    app.delete(format!(
        "/alpha/settings/groups/{}/members/{}",
        viewer.id, s.alpha_user.id
    ))
    .acting_as(&manager)
    .json(json!({}))
    .await
    .assert_redirect();
    assert_eq!(group_ids(&s.alpha, &s.alpha_user).await?, vec![admin_group.id]);

    // The editor can hand out a group whose permissions they hold.
    let user_managers = Group::query()
        .filter(Group::company_id.eq(s.alpha.id) & Group::name.eq("User managers"))
        .first_or_fail()
        .await?;
    app.post("/alpha/settings/group-assignments")
        .acting_as(&manager)
        .json(json!({ "user_ids": [other.id], "group_id": user_managers.id, "action": "add" }))
        .await
        .assert_redirect();
    assert_eq!(group_ids(&s.alpha, &other).await?, vec![user_managers.id]);

    Ok(())
}

#[laravel::test]
async fn group_editors_cannot_add_permissions_they_lack(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;
    let editor = User::factory().create().await?;
    join(&s.alpha, &editor).await?;
    custom_group(&s.alpha, "Group editors", &["roles:manage", "products:view"], &editor).await?;
    let inventory_manager = group(&s.alpha, "inventory_manager").await?;
    let inventory_user = group(&s.alpha, "inventory_user").await?;
    let viewer = group(&s.alpha, "viewer").await?;

    app.post("/alpha/settings/groups")
        .acting_as(&editor)
        .json(json!({ "name": "Auditors", "app": null, "permissions": ["audit:view"] }))
        .await
        .assert_invalid(&["permissions"]);
    app.post("/alpha/settings/groups")
        .acting_as(&editor)
        .json(json!({ "name": "Auditors", "app": null, "implies": [inventory_user.id] }))
        .await
        .assert_invalid(&["implies"]);

    app.put(format!("/alpha/settings/groups/{}", viewer.id))
        .acting_as(&editor)
        .json(json!({
            "name": "Viewer",
            "app": null,
            "permissions": ["dashboard:view", "audit:view"],
            "implies": [],
        }))
        .await
        .assert_invalid(&["permissions"]);

    // Renaming keeps the permissions the editor lacks; adding one they hold is fine.
    let mut kept = inventory_manager
        .permissions()
        .pluck(GroupPermission::permission)
        .await?;
    kept.push("products:view".to_owned());
    app.put(format!("/alpha/settings/groups/{}", inventory_manager.id))
        .acting_as(&editor)
        .json(json!({
            "name": "Stock managers",
            "app": "inventory",
            "level": 2,
            "permissions": kept,
            "implies": [inventory_user.id],
        }))
        .await
        .assert_redirect();
    let mut saved = inventory_manager
        .permissions()
        .pluck(GroupPermission::permission)
        .await?;
    saved.sort();
    kept.sort();
    assert_eq!(saved, kept);
    assert_eq!(Group::find_or_fail(inventory_manager.id).await?.name, "Stock managers");

    Ok(())
}

#[laravel::test]
async fn denying_users_manage_to_the_last_administrator_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["settings_admin"]).await?;

    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "granted": [], "denied": ["users:manage"] }))
        .await
        .assert_invalid(&["denied"]);
    assert!(has(&permissions(&app, &s.alpha_user, "alpha").await, "users:manage"));

    // An Administrator denied users:manage doesn't count as one.
    let other = User::factory().create().await?;
    join(&s.alpha, &other).await?;
    put_in_groups(&s.alpha, &other, &["settings_admin"]).await?;
    app.put(format!("/alpha/settings/users/{}/overrides", other.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "granted": [], "denied": ["users:manage"] }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "group_ids": [] }))
        .await
        .assert_invalid(&["groups"]);

    // With a second working Administrator, the first may be denied.
    app.put(format!("/alpha/settings/users/{}/overrides", other.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "granted": [], "denied": [] }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "granted": [], "denied": ["users:manage"] }))
        .await
        .assert_redirect();
    assert!(!has(&permissions(&app, &s.alpha_user, "alpha").await, "users:manage"));

    Ok(())
}

#[laravel::test]
async fn super_admins_can_hand_out_any_access(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = User::factory().super_admin().create().await?;
    let admin_group = group(&s.alpha, "settings_admin").await?;
    let inventory_user = group(&s.alpha, "inventory_user").await?;

    app.put(format!("/alpha/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": [admin_group.id] }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "granted": ["stock-movements:adjust"], "denied": [] }))
        .await
        .assert_redirect();
    app.post("/alpha/settings/group-assignments")
        .acting_as(&admin)
        .json(json!({ "user_ids": [s.alpha_user.id], "group_id": inventory_user.id, "action": "add" }))
        .await
        .assert_redirect();
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(json!({ "name": "Auditors", "app": null, "permissions": ["audit:view"], "implies": [inventory_user.id] }))
        .await
        .assert_redirect();
    let auditors = Group::query()
        .filter(Group::company_id.eq(s.alpha.id) & Group::name.eq("Auditors"))
        .first_or_fail()
        .await?;
    app.post(format!("/alpha/settings/groups/{}/members", auditors.id))
        .acting_as(&admin)
        .json(json!({ "user_id": s.alpha_user.id }))
        .await
        .assert_redirect();
    assert_eq!(group_ids(&s.alpha, &s.alpha_user).await?.len(), 3);

    Ok(())
}
