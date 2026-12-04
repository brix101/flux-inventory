mod support;

use app::audit::{self, FieldChange, Record};
use app::models::{AuditLog, Company, Group, User};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::json;
use support::{group, join, put_in_groups, two_companies};

async fn entries(record_type: &str, record_id: i64) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::record_type.eq(record_type) & AuditLog::record_id.eq(record_id))
        .order_by(AuditLog::id)
        .get()
        .await
}

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old: old.map(str::to_owned),
        new: new.map(str::to_owned),
    }
}

async fn admin_of(company: &Company) -> laravel::Result<User> {
    let admin = create!(User::factory() { name: "Ada Admin" }).await?;
    join(company, &admin).await?;
    put_in_groups(company, &admin, &["settings_admin"]).await?;
    Ok(admin)
}

#[laravel::test]
async fn an_edit_writes_one_entry_with_readable_values(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let viewer = group(&s.alpha, "viewer").await?;
    let before = entries("group", viewer.id).await?.len();

    app.put(format!("/alpha/settings/groups/{}", viewer.id))
        .acting_as(&admin)
        .json(
            json!({ "name": "Readers", "app": "sales", "level": 0, "permissions": ["dashboard:view"], "implies": [] }),
        )
        .await
        .assert_redirect();

    let logs = entries("group", viewer.id).await?;
    assert_eq!(logs.len(), before + 1, "one save, one entry");
    let log = logs.last().unwrap();
    assert_eq!(log.event, "group.changed");
    assert_eq!(log.user_name, "Ada Admin");
    assert_eq!(log.user_id, Some(admin.id));
    assert_eq!(log.company_id, Some(s.alpha.id));
    assert!(log.request_id.is_some() && log.ip.is_some());
    assert!(log.changes.0.contains(&change("Name", Some("Viewer"), Some("Readers"))));
    assert!(log.changes.0.contains(&change("App", None, Some("Sales"))));
    let permissions = log.changes.0.iter().find(|c| c.field == "Permissions").unwrap();
    assert_eq!(permissions.new.as_deref(), Some("View the dashboard"));
    assert!(permissions.old.as_deref().unwrap().contains("View products"));

    Ok(())
}

#[laravel::test]
async fn an_edit_that_changes_nothing_writes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let inventory_user = group(&s.alpha, "inventory_user").await?;
    let permissions = inventory_user
        .permissions()
        .get()
        .await?
        .into_iter()
        .map(|p| p.permission)
        .collect::<Vec<_>>();
    let before = AuditLog::query().count().await?;

    app.put(format!("/alpha/settings/groups/{}", inventory_user.id))
        .acting_as(&admin)
        .json(json!({ "name": "User", "app": "inventory", "level": 1, "permissions": permissions, "implies": [] }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "granted": [], "denied": [] }))
        .await
        .assert_redirect();

    assert_eq!(AuditLog::query().count().await?, before);

    Ok(())
}

#[laravel::test]
async fn a_failed_save_leaves_no_entry(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let before = AuditLog::query().count().await?;

    // The last administrator can't remove themselves: the change and its entry roll back.
    app.put(format!("/alpha/settings/users/{}/groups", admin.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": [] }))
        .await
        .assert_invalid(&["groups"]);
    assert_eq!(AuditLog::query().count().await?, before);

    let viewer = group(&s.alpha, "viewer").await?;
    let failed: laravel::Result<()> = audit::transaction(async || {
        let mut viewer = viewer.clone();
        update!(viewer { name: "Renamed" }).await?;
        Err(laravel::abort(500))
    })
    .await;
    assert!(failed.is_err());
    assert_eq!(AuditLog::query().count().await?, before);
    assert_eq!(group(&s.alpha, "viewer").await?.name, "Viewer");

    Ok(())
}

#[laravel::test]
async fn the_log_cannot_be_changed_or_deleted(_app: Application) -> laravel::Result<()> {
    audit::change(
        Record::new("company", 1, "Alpha", Some(1)),
        "updated",
        "Name",
        Some("A".into()),
        Some("B".into()),
    )
    .await?;
    assert_eq!(AuditLog::query().count().await?, 1);

    let updated = db::query!("UPDATE audit_logs SET user_name = 'Someone else'")
        .update()
        .await;
    let message = updated.expect_err("UPDATE audit_logs must be refused").to_string();
    assert!(message.contains("append-only"), "{message}");

    let deleted = db::transaction(async |_| db::query!("DELETE FROM audit_logs").delete().await).await;
    let message = deleted.expect_err("DELETE FROM audit_logs must be refused").to_string();
    assert!(message.contains("append-only"), "{message}");

    Ok(())
}

#[laravel::test]
async fn one_save_of_a_users_access_gives_one_entry(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["viewer"]).await?;
    let sales = group(&s.alpha, "sales_manager").await?;
    let inventory = group(&s.alpha, "inventory_user").await?;

    app.put(format!("/alpha/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": [sales.id, inventory.id] }))
        .await
        .assert_redirect();

    let logs = entries("user", s.alpha_user.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].event, "user.access_changed");
    assert_eq!(logs[0].company_id, Some(s.alpha.id));
    assert_eq!(
        logs[0].changes.0,
        vec![change(
            "Groups",
            Some("Viewer"),
            Some("Inventory: User, Sales: Manager")
        )]
    );

    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "granted": ["stock-movements:adjust"], "denied": ["quotations:confirm"] }))
        .await
        .assert_redirect();

    let logs = entries("user", s.alpha_user.id).await?;
    assert_eq!(logs.len(), 2);
    assert_eq!(
        logs[1].changes.0,
        vec![change(
            "Overrides",
            None,
            Some("Granted: Adjust stock; Denied: Confirm quotations")
        )]
    );

    // Bulk: one entry per person.
    let other = User::factory().create().await?;
    join(&s.alpha, &other).await?;
    let viewer = group(&s.alpha, "viewer").await?;
    app.post("/alpha/settings/group-assignments")
        .acting_as(&admin)
        .json(json!({ "user_ids": [s.alpha_user.id, other.id], "group_id": viewer.id, "action": "add" }))
        .await
        .assert_redirect();
    assert_eq!(entries("user", s.alpha_user.id).await?.len(), 3);
    assert_eq!(entries("user", other.id).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn creating_and_deleting_a_group_is_logged(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let inventory = group(&s.alpha, "inventory_user").await?;

    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(json!({ "name": "Auditor", "app": null, "permissions": ["audit:view"], "implies": [inventory.id] }))
        .await
        .assert_redirect();
    let auditor = Group::query()
        .filter(Group::company_id.eq(s.alpha.id) & Group::name.eq("Auditor"))
        .first_or_fail()
        .await?;

    let logs = entries("group", auditor.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].event, "created");
    assert!(logs[0].changes.0.contains(&change("Name", None, Some("Auditor"))));
    assert!(
        logs[0]
            .changes
            .0
            .contains(&change("Permissions", None, Some("View the audit log")))
    );
    assert!(
        logs[0]
            .changes
            .0
            .contains(&change("Includes", None, Some("Inventory: User")))
    );

    app.delete(format!("/alpha/settings/groups/{}", auditor.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect();
    let logs = entries("group", auditor.id).await?;
    assert_eq!(logs.len(), 2);
    assert_eq!(logs[1].event, "deleted");

    Ok(())
}

#[laravel::test]
async fn the_audit_log_page_shows_only_this_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let alpha_admin = admin_of(&s.alpha).await?;
    let beta_admin = admin_of(&s.beta).await?;
    let beta_viewer = group(&s.beta, "viewer").await?;

    app.put(format!("/beta/settings/users/{}/groups", s.beta_user.id))
        .acting_as(&beta_admin)
        .json(json!({ "group_ids": [beta_viewer.id] }))
        .await
        .assert_redirect();

    app.get("/alpha/settings/audit")
        .acting_as(&alpha_admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/audit/Index")
        .satisfies("entries.data", |rows: Vec<serde_json::Value>| {
            !rows.is_empty() && rows.iter().all(|row| row["recordType"] != "user")
        });

    app.get("/beta/settings/audit?event=user.access_changed")
        .acting_as(&beta_admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("entries.data", 1)
        .equals("entries.data.0.userName", "Ada Admin")
        .equals("filters.event", "user.access_changed");

    // Needs audit:view.
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    app.get("/alpha/settings/audit")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn record_pages_load_their_history_after_the_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let viewer = group(&s.alpha, "viewer").await?;

    app.put(format!("/alpha/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": [viewer.id] }))
        .await
        .assert_redirect();

    let page = app
        .get(format!("/alpha/settings/users/{}", s.alpha_user.id))
        .acting_as(&admin)
        .await
        .assert_inertia();
    page.missing("history");
    page.load_deferred_props()
        .await
        .has_count("history", 1)
        .equals("history.0.event", "user.access_changed")
        .equals("history.0.changes.0.new", "Viewer");

    let page = app
        .get(format!("/alpha/settings/groups/{}", viewer.id))
        .acting_as(&admin)
        .await
        .assert_inertia();
    page.load_deferred_props()
        .await
        .satisfies("history", |rows: Vec<serde_json::Value>| {
            rows.iter().any(|row| row["event"] == "created")
        });

    Ok(())
}
