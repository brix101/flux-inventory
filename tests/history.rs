mod support;

use std::borrow::Cow;

use app::access::{self, Permission};
use app::audit::{self, FieldChange, Record};
use app::models::{AuditLog, Company, Group, Invitation, User};
use laravel::db::{self, Value};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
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
    put_in_groups(company, &admin, &[access::ADMINISTRATOR]).await?;
    Ok(admin)
}

fn company_record(company: &Company) -> Record {
    Record::new("company", company.id, &company.name, Some(company.id))
}

/// The path and query of an absolute pagination URL, for `app.get`.
fn path_of(url: &str) -> String {
    let start = url.find("/alpha/").expect("company path");
    url[start..].to_owned()
}

// --- Buffer scope and nesting -------------------------------------------------------------

#[laravel::test]
async fn a_write_after_the_commit_is_still_logged(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let viewer = group(&s.alpha, "viewer").await?;
    let before = entries("group", viewer.id).await?.len();

    let later = viewer.clone();
    audit::transaction(async move || {
        db::after_commit(async move || {
            let mut later = later;
            update!(later { name: "Readers" }).await?;
            Ok(())
        })
        .await
    })
    .await?;

    let logs = entries("group", viewer.id).await?;
    assert_eq!(logs.len(), before + 1, "the after-commit update is logged");
    assert_eq!(
        logs[before].changes.0,
        vec![change("Name", Some("Viewer"), Some("Readers"))]
    );

    Ok(())
}

#[laravel::test]
async fn a_nested_audit_transaction_joins_the_outer_entry(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut viewer = group(&s.alpha, "viewer").await?;
    let before = entries("group", viewer.id).await?.len();

    audit::transaction(async || {
        update!(viewer { name: "Readers" }).await?;
        audit::transaction(async || {
            update!(viewer { level: 5 }).await?;
            Ok(())
        })
        .await
    })
    .await?;

    let logs = entries("group", viewer.id).await?;
    assert_eq!(logs.len(), before + 1, "one record, one save, one entry");
    assert!(
        logs[before]
            .changes
            .0
            .contains(&change("Name", Some("Viewer"), Some("Readers")))
    );
    assert!(
        logs[before]
            .changes
            .0
            .contains(&change("Level", Some("Level 0"), Some("Level 5")))
    );

    Ok(())
}

#[laravel::test]
async fn a_group_level_change_reads_as_level_n(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let inventory_user = group(&s.alpha, "inventory_user").await?;
    assert_eq!(inventory_user.level, 1);
    let permissions = inventory_user
        .permissions()
        .get()
        .await?
        .into_iter()
        .map(|p| p.permission)
        .collect::<Vec<_>>();
    let before = entries("group", inventory_user.id).await?.len();

    app.put(format!("/alpha/settings/groups/{}", inventory_user.id))
        .acting_as(&admin)
        .json(json!({ "name": "User", "app": "inventory", "level": 3, "permissions": permissions, "implies": [] }))
        .await
        .assert_redirect();

    let logs = entries("group", inventory_user.id).await?;
    assert_eq!(logs.len(), before + 1);
    assert_eq!(logs[before].event, "updated");
    assert_eq!(
        logs[before].changes.0,
        vec![change("Level", Some("Level 1"), Some("Level 3"))]
    );

    Ok(())
}

#[laravel::test]
async fn a_failed_nested_audit_transaction_leaves_no_entries(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut viewer = group(&s.alpha, "viewer").await?;
    let mut sales = group(&s.alpha, "sales_all").await?;
    let viewer_before = entries("group", viewer.id).await?.len();
    let sales_before = entries("group", sales.id).await?.len();

    audit::transaction(async || {
        update!(viewer { name: "Readers" }).await?;
        let failed: laravel::Result<()> = audit::transaction(async || {
            update!(sales { name: "Sellers" }).await?;
            Err(laravel::Error::msg("changed my mind"))
        })
        .await;
        assert!(failed.is_err());
        Ok(())
    })
    .await?;

    assert_eq!(entries("group", viewer.id).await?.len(), viewer_before + 1);
    assert_eq!(
        entries("group", sales.id).await?.len(),
        sales_before,
        "the rolled-back savepoint left an entry behind"
    );

    Ok(())
}

// --- Merging ------------------------------------------------------------------------------

#[laravel::test]
async fn a_record_created_and_deleted_in_one_save_leaves_nothing(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    let id = audit::transaction(async || {
        let temp = create!(Group {
            company_id: s.alpha.id,
            name: "Temporary",
        })
        .await?;
        let id = temp.id;
        temp.delete().await?;
        Ok(id)
    })
    .await?;

    assert!(entries("group", id).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn different_named_events_on_one_record_stay_separate(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let record = company_record(&s.alpha);

    audit::transaction(async || {
        audit::change(record.clone(), "test.one", "First", None, Some("1".into())).await?;
        audit::change(record.clone(), "test.two", "Second", None, Some("2".into())).await?;
        audit::change(record.clone(), "test.one", "Third", None, Some("3".into())).await
    })
    .await?;

    let mut logs = entries("company", s.alpha.id).await?;
    logs.retain(|log| log.event.starts_with("test."));
    let events: Vec<&str> = logs.iter().map(|log| log.event.as_str()).collect();
    assert_eq!(events, ["test.one", "test.two"]);
    assert_eq!(
        logs[0].changes.0,
        vec![change("First", None, Some("1")), change("Third", None, Some("3"))]
    );
    assert_eq!(logs[1].changes.0, vec![change("Second", None, Some("2"))]);

    Ok(())
}

#[laravel::test]
async fn a_no_op_change_outside_a_transaction_writes_nothing(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let record = company_record(&s.alpha);
    let before = entries("company", s.alpha.id).await?.len();

    audit::change(record.clone(), "test.same", "Name", Some("A".into()), Some("A".into())).await?;
    assert_eq!(entries("company", s.alpha.id).await?.len(), before);

    audit::change(record, "test.real", "Name", Some("A".into()), Some("B".into())).await?;
    let logs = entries("company", s.alpha.id).await?;
    assert_eq!(logs.len(), before + 1);
    assert_eq!(logs[before].changes.0, vec![change("Name", Some("A"), Some("B"))]);

    Ok(())
}

// --- Values -------------------------------------------------------------------------------

#[test]
fn a_decimal_with_another_scale_is_not_a_change() {
    let decimal = |text: &str| -> Value<'static> {
        let value: Decimal = text.parse().unwrap();
        Value::Decimal(Some(Cow::Owned(value)))
    };

    assert!(!audit::differs(&decimal("10.4"), &decimal("10.4000")));
    assert!(audit::differs(&decimal("10.4"), &decimal("10.41")));
    assert!(audit::differs(&Value::Decimal(None), &decimal("0")));
}

#[laravel::test]
async fn a_timestamp_shows_in_the_companys_timezone(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    assert_eq!(s.alpha.timezone, "Asia/Manila");

    let mut invitation = audit::transaction(async || {
        create!(Invitation {
            company: &s.alpha,
            email: "someone@example.com",
            expires_at: laravel::now().plus(7.days()),
        })
        .await
    })
    .await?;
    // 10:00 UTC is 18:00 in Manila.
    let accepted_at: Timestamp = "2026-06-01T10:00:00Z".parse().unwrap();
    audit::transaction(async || {
        update!(invitation {
            accepted_at: accepted_at
        })
        .await?;
        Ok(())
    })
    .await?;

    let logs = entries("invitation", invitation.id).await?;
    assert_eq!(logs.len(), 2);
    assert_eq!(logs[0].event, "invitation.sent");
    assert_eq!(
        logs[0].changes.0,
        vec![change("Email", None, Some("someone@example.com"))]
    );
    assert_eq!(logs[1].event, "invitation.accepted");
    let accepted = logs[1]
        .changes
        .0
        .iter()
        .find(|c| c.field == "Accepted")
        .expect("Accepted");
    assert_eq!(accepted.old, None);
    let shown = accepted.new.as_deref().unwrap();
    assert!(shown.starts_with("2026-06-01 18:00"), "got {shown}");

    Ok(())
}

// --- Deleting a group ---------------------------------------------------------------------

#[laravel::test]
async fn deleting_a_group_logs_its_members_and_the_groups_that_include_it(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let sales_manager = group(&s.alpha, "sales_manager").await?;

    let auditor = audit::transaction(async || {
        let auditor = create!(Group {
            company_id: s.alpha.id,
            name: "Auditor",
        })
        .await?;
        access::set_group_permissions(&auditor, &[Permission::AuditView]).await?;
        access::add_to_group(&auditor, &s.alpha_user).await?;
        let mut implied: Vec<i64> = sales_manager.implies().get().await?.iter().map(|g| g.id).collect();
        implied.push(auditor.id);
        access::set_group_implies(&sales_manager, &implied).await?;
        Ok(auditor)
    })
    .await?;
    let member_before = entries("user", s.alpha_user.id).await?.len();
    let manager_before = entries("group", sales_manager.id).await?.len();

    app.delete(format!("/alpha/settings/groups/{}", auditor.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect();

    let member_logs = entries("user", s.alpha_user.id).await?;
    assert_eq!(
        member_logs.len(),
        member_before + 1,
        "the member's history shows the loss"
    );
    let lost = member_logs.last().unwrap();
    assert_eq!(lost.event, access::USER_ACCESS_CHANGED);
    assert_eq!(lost.user_name, "Ada Admin");
    assert_eq!(lost.changes.0, vec![change("Groups", Some("Auditor"), None)]);

    let manager_logs = entries("group", sales_manager.id).await?;
    assert_eq!(
        manager_logs.len(),
        manager_before + 1,
        "the including group's history shows it"
    );
    let includes = manager_logs.last().unwrap();
    assert_eq!(includes.event, access::GROUP_CHANGED);
    let field = includes
        .changes
        .0
        .iter()
        .find(|c| c.field == "Includes")
        .expect("Includes");
    assert!(field.old.as_deref().unwrap().contains("Auditor"));
    assert!(!field.new.as_deref().unwrap_or_default().contains("Auditor"));

    let deleted = entries("group", auditor.id).await?.pop().unwrap();
    assert_eq!(deleted.event, "deleted");
    assert!(deleted.changes.0.contains(&change("Name", Some("Auditor"), None)));
    assert!(
        deleted
            .changes
            .0
            .contains(&change("Permissions", Some("View the audit log"), None))
    );

    Ok(())
}

// --- Audit log page -----------------------------------------------------------------------

#[laravel::test]
async fn the_audit_log_pages_with_previous_and_next(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    for n in 0..60 {
        audit::change(
            Record::new("company", s.alpha.id, format!("Entry {n}"), Some(s.alpha.id)),
            "test.page",
            "Name",
            None,
            Some(n.to_string()),
        )
        .await?;
    }

    let first = app
        .get("/alpha/settings/audit?event=test.page")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    first
        .has_count("entries.data", 50)
        .equals("entries.data.0.recordLabel", "Entry 59")
        .missing("entries.total")
        .equals("entries.prev_page_url", serde_json::Value::Null);
    let next = first
        .prop("entries.next_page_url")
        .and_then(|url| url.as_str())
        .expect("next page")
        .to_owned();
    assert!(
        next.contains("event=test.page"),
        "filters stay on the next page: {next}"
    );

    let second = app
        .get(path_of(&next))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    second
        .has_count("entries.data", 10)
        .equals("entries.data.0.recordLabel", "Entry 9")
        .equals("entries.next_page_url", serde_json::Value::Null)
        .satisfies("entries.prev_page_url", |url: Option<String>| url.is_some());

    Ok(())
}

#[laravel::test]
async fn the_audit_log_filter_options_come_from_the_code(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    app.get("/alpha/settings/audit?record_type=invitation")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("entries.data", 0)
        .equals("filters.record_type", "invitation")
        .satisfies("events", |events: Vec<String>| {
            [
                "created",
                "updated",
                "deleted",
                "invitation.sent",
                "invitation.accepted",
                "user.access_changed",
            ]
            .iter()
            .all(|event| events.iter().any(|e| e == event))
        })
        .satisfies("recordTypes", |types: Vec<String>| {
            ["company", "group", "invitation", "user"]
                .iter()
                .all(|kind| types.iter().any(|t| t == kind))
        });

    Ok(())
}

#[laravel::test]
async fn every_row_on_the_audit_log_belongs_to_the_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let alpha_admin = admin_of(&s.alpha).await?;
    let beta_admin = admin_of(&s.beta).await?;
    // One person in both companies, with access changes in each.
    let root = User::factory().super_admin().create().await?;
    let both = create!(User::factory() { name: "Both Companies" }).await?;
    join(&s.alpha, &both).await?;
    join(&s.beta, &both).await?;

    let alpha_viewer = group(&s.alpha, "viewer").await?;
    let beta_viewer = group(&s.beta, "viewer").await?;
    app.put(format!("/alpha/settings/users/{}/groups", both.id))
        .acting_as(&root)
        .json(json!({ "group_ids": [alpha_viewer.id] }))
        .await
        .assert_redirect();
    app.put(format!("/beta/settings/users/{}/groups", both.id))
        .acting_as(&root)
        .json(json!({ "group_ids": [beta_viewer.id] }))
        .await
        .assert_redirect();

    let page = app
        .get("/alpha/settings/audit")
        .acting_as(&alpha_admin)
        .await
        .assert_ok()
        .assert_inertia();
    let ids: Vec<i64> = page
        .prop("entries.data")
        .and_then(|rows| rows.as_array())
        .expect("entries")
        .iter()
        .map(|row| row["id"].as_i64().unwrap())
        .collect();
    assert!(!ids.is_empty());
    for id in ids {
        let log = AuditLog::query().filter(AuditLog::id.eq(id)).first_or_fail().await?;
        assert_eq!(log.company_id, Some(s.alpha.id), "entry {id} is from another company");
    }

    // The person's history is separate in each company.
    for (company, admin, group_name) in [(&s.alpha, &alpha_admin, "Viewer"), (&s.beta, &beta_admin, "Viewer")] {
        let page = app
            .get(format!("/{}/settings/users/{}", company.code, both.id))
            .acting_as(admin)
            .await
            .assert_inertia();
        let loaded = page.load_deferred_props().await;
        let history = loaded
            .prop("history")
            .and_then(|rows| rows.as_array())
            .expect("history")
            .clone();
        assert_eq!(history.len(), 1, "one access change in {}", company.code);
        assert_eq!(history[0]["changes"][0]["new"], group_name);
        let log = AuditLog::query()
            .filter(AuditLog::id.eq(history[0]["id"].as_i64().unwrap()))
            .first_or_fail()
            .await?;
        assert_eq!(log.company_id, Some(company.id));
    }

    Ok(())
}

#[laravel::test]
async fn a_default_groups_created_entry_lists_its_permissions_and_includes(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = group(&s.alpha, "sales_manager").await?;

    let logs = entries("group", manager.id).await?;
    assert_eq!(logs.len(), 1, "one entry for the whole creation");
    assert_eq!(logs[0].event, "created");
    let field = |name: &str| logs[0].changes.0.iter().find(|c| c.field == name).cloned();
    assert_eq!(field("Name").unwrap().new.as_deref(), Some("Manager"));
    assert!(field("Permissions").unwrap().new.unwrap().contains("Delete quotations"));
    assert!(
        field("Includes")
            .unwrap()
            .new
            .unwrap()
            .contains("Sales: User: all documents")
    );

    Ok(())
}

#[laravel::test]
async fn the_user_filter_lists_everyone_in_the_log_and_only_this_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let root = create!(User::factory() { name: "Root Admin", is_super_admin: true }).await?;
    let gone = create!(User::factory() { name: "Gone Person" }).await?;
    let beta_only = create!(User::factory() { name: "Beta Only" }).await?;

    for (actor, company) in [(&root, &s.alpha), (&gone, &s.alpha), (&beta_only, &s.beta)] {
        audit::act_as(actor);
        audit::change(
            company_record(company),
            "test.actor",
            "Name",
            None,
            Some(actor.name.clone()),
        )
        .await?;
    }

    app.get("/alpha/settings/audit")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("users", |users: Vec<serde_json::Value>| {
            let labels: Vec<&str> = users.iter().filter_map(|u| u["label"].as_str()).collect();
            labels.contains(&"Root Admin") && labels.contains(&"Gone Person") && !labels.contains(&"Beta Only")
        });

    Ok(())
}
