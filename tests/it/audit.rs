use crate::support;

use std::collections::BTreeMap;

use crate::support::{group, join, put_in_groups, two_companies};
use app::access::{self, Permission};
use app::audit::{self, FieldChange, Record};
use app::http::handlers::invitations;
use app::models::{AuditLog, Company, Group, Invitation, User};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{mail, url};
use serde_json::json;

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

/// An Administrator who is also in every default group, so they hold every permission they hand
/// out (nobody can give access they don't have themselves).
async fn admin_of(company: &Company) -> laravel::Result<User> {
    let admin = create!(User::factory() { name: "Ada Admin" }).await?;
    join(company, &admin).await?;
    let keys: Vec<&str> = access::DEFAULT_GROUPS.iter().map(|g| g.key).collect();
    put_in_groups(company, &admin, &keys).await?;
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

// ---------------------------------------------------------------------------------------------
// Independent tests (tester, Sprint 3)
// ---------------------------------------------------------------------------------------------

fn path_of(signed: String) -> String {
    let start = signed.find("/invitations/").expect("invitation path");
    signed[start..].to_owned()
}

async fn open_invitation(company: &Company, email: &str) -> laravel::Result<String> {
    let invitation = create!(Invitation {
        company: company,
        email: email,
        expires_at: laravel::now().plus(7.days()),
    })
    .await?;
    Ok(path_of(url::temporary_signed_route(
        invitations::show,
        7.days(),
        &invitation,
    )?))
}

/// Writes one entry on the company's own record, as a system change outside any request.
async fn system_entry(company: &Company, event: &str, label: &str) -> laravel::Result<()> {
    audit::change(
        Record::new("company", company.id, label, Some(company.id)),
        event,
        "Name",
        Some("Old".into()),
        Some("New".into()),
    )
    .await
}

async fn company_log_count(company: &Company) -> laravel::Result<u64> {
    AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id))
        .count()
        .await
}

fn all_changes_text(logs: &[AuditLog]) -> String {
    logs.iter()
        .map(|log| serde_json::to_string(&log.changes.0).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

#[laravel::test]
async fn an_entry_records_the_actor_company_request_id_and_ip(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let viewer = group(&s.alpha, "viewer").await?;

    app.put(format!("/alpha/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&admin)
        .header("x-request-id", "req-tester-0001")
        .with_ip([203, 0, 113, 7])
        .json(json!({ "group_ids": [viewer.id] }))
        .await
        .assert_redirect();

    let log = entries("user", s.alpha_user.id).await?.pop().expect("entry");
    assert_eq!(log.user_id, Some(admin.id));
    assert_eq!(log.user_name, "Ada Admin");
    assert_eq!(log.company_id, Some(s.alpha.id));
    assert_eq!(log.request_id.as_deref(), Some("req-tester-0001"));
    assert_eq!(log.ip, Some("203.0.113.7".parse().unwrap()));
    assert_eq!(log.record_label, s.alpha_user.name);
    assert_eq!((log.subject_type.as_str(), log.subject_id), ("user", s.alpha_user.id));

    Ok(())
}

#[laravel::test]
async fn changes_outside_a_request_are_written_as_system(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    system_entry(&s.alpha, "updated", "Alpha").await?;

    let log = AuditLog::query().order_by(AuditLog::id.desc()).first_or_fail().await?;
    assert_eq!(log.user_name, "System");
    assert_eq!(log.user_id, None);
    assert_eq!(log.request_id, None);

    Ok(())
}

#[laravel::test]
async fn updated_at_and_untracked_columns_are_never_logged(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let viewer = group(&s.alpha, "viewer").await?;

    app.put(format!("/alpha/settings/groups/{}", viewer.id))
        .acting_as(&admin)
        .json(json!({ "name": "Readers", "app": null, "permissions": [], "implies": [] }))
        .await
        .assert_redirect();

    // Company: `code` and `updated_at` are not tracked; the rest is shown as people read it.
    let mut alpha = s.alpha.clone();
    audit::transaction(async || {
        update!(alpha {
            code: "alpha-2",
            is_active: false,
            name: "Alpha Trading",
        })
        .await
    })
    .await?;
    let company_log = entries("company", s.alpha.id).await?.pop().expect("company entry");
    assert_eq!(company_log.event, "updated");
    assert_eq!(
        company_log.changes.0,
        vec![
            change("Name", Some("Alpha"), Some("Alpha Trading")),
            change("Active", Some("Yes"), Some("No")),
        ],
        "the code and updated_at are not tracked"
    );

    let allowed = [
        "Name",
        "App",
        "Level",
        "Permissions",
        "Includes",
        "Groups",
        "Overrides",
        "Company",
        "Email",
        "Accepted",
        "Currency",
        "Timezone",
        "Active",
        // The main warehouse and its location, created with each company.
        "Code",
        "Warehouse",
    ];
    for log in AuditLog::query().get().await? {
        for field in &log.changes.0 {
            assert!(
                allowed.contains(&field.field.as_str()),
                "unexpected field {:?} in {} {}",
                field.field,
                log.record_type,
                log.event
            );
        }
    }

    Ok(())
}

#[laravel::test]
async fn passwords_and_hashes_never_reach_the_log(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let link = open_invitation(&s.alpha, "new@example.com").await?;

    app.post(&link)
        .form([
            ("name", "New Person"),
            ("password", "a-good-password"),
            ("password_confirmation", "a-good-password"),
        ])
        .await
        .assert_redirect_to("/alpha/dashboard");

    let invitation = Invitation::query()
        .filter(Invitation::email.eq("new@example.com"))
        .first_or_fail()
        .await?;
    let logs = AuditLog::query().get().await?;
    let text = all_changes_text(&logs);
    assert!(!text.contains("a-good-password"), "{text}");
    assert!(!text.contains("$2"), "a password hash was logged: {text}");
    assert!(!text.contains(&link), "the signed link was logged: {text}");

    // The invitation entry only shows the email and when it was accepted.
    let invitation_logs = entries("invitation", invitation.id).await?;
    assert_eq!(invitation_logs.len(), 2, "created, then accepted");
    assert_eq!(
        invitation_logs[0].changes.0,
        vec![change("Email", None, Some("new@example.com"))]
    );
    assert_eq!(invitation_logs[1].changes.0.len(), 1);
    assert_eq!(invitation_logs[1].changes.0[0].field, "Accepted");
    assert_eq!(invitation_logs[1].changes.0[0].old, None);
    assert!(invitation_logs[1].changes.0[0].new.is_some());

    Ok(())
}

#[laravel::test]
async fn accepting_an_invitation_is_logged_as_the_person_who_accepted(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let link = open_invitation(&s.alpha, "new@example.com").await?;

    app.post(&link)
        .form([
            ("name", "New Person"),
            ("password", "a-good-password"),
            ("password_confirmation", "a-good-password"),
        ])
        .await
        .assert_redirect_to("/alpha/dashboard");
    let person = User::query()
        .filter(User::email.eq("new@example.com"))
        .first_or_fail()
        .await?;

    let logs = entries("user", person.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].event, "user.joined");
    assert_eq!(logs[0].company_id, Some(s.alpha.id));
    assert_eq!(logs[0].user_id, Some(person.id));
    assert_eq!(logs[0].user_name, "New Person");
    assert_eq!(logs[0].changes.0, vec![change("Company", None, Some("Alpha"))]);

    let accepted = AuditLog::query()
        .filter(AuditLog::record_type.eq("invitation"))
        .order_by(AuditLog::id.desc())
        .first_or_fail()
        .await?;
    assert_eq!(accepted.user_name, "New Person");
    assert_eq!(
        (accepted.subject_type.as_str(), accepted.subject_id),
        ("company", s.alpha.id)
    );

    Ok(())
}

#[laravel::test]
async fn accepting_an_invitation_records_the_request_id_and_ip(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let link = open_invitation(&s.alpha, "new@example.com").await?;

    app.post(&link)
        .header("x-request-id", "req-accept-0001")
        .with_ip([198, 51, 100, 9])
        .form([
            ("name", "New Person"),
            ("password", "a-good-password"),
            ("password_confirmation", "a-good-password"),
        ])
        .await
        .assert_redirect_to("/alpha/dashboard");

    let joined = AuditLog::query()
        .filter(AuditLog::event.eq("user.joined"))
        .first_or_fail()
        .await?;
    assert_eq!(
        joined.request_id.as_deref(),
        Some("req-accept-0001"),
        "entries written while accepting an invitation have no request id"
    );
    assert_eq!(joined.ip, Some("198.51.100.9".parse().unwrap()));

    Ok(())
}

#[laravel::test]
async fn inviting_someone_is_logged_on_the_company(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    // A new email: an invitation entry, shown on the company.
    app.post("/alpha/settings/users")
        .acting_as(&admin)
        .from("/alpha/settings/users")
        .form([("email", "someone@example.com")])
        .await
        .assert_redirect_back_without_errors();
    let invited = AuditLog::query()
        .filter(AuditLog::record_type.eq("invitation"))
        .first_or_fail()
        .await?;
    assert_eq!(invited.event, "invitation.sent");
    assert_eq!(invited.user_name, "Ada Admin");
    assert_eq!(invited.company_id, Some(s.alpha.id));
    assert_eq!(
        invited.changes.0,
        vec![change("Email", None, Some("someone@example.com"))]
    );

    // An existing account gets an invitation too, and nothing on their history until they
    // accept it themselves.
    app.post("/alpha/settings/users")
        .acting_as(&admin)
        .from("/alpha/settings/users")
        .form([("email", s.beta_user.email.as_str())])
        .await
        .assert_redirect_back_without_errors();
    let invited = AuditLog::query()
        .filter(AuditLog::record_type.eq("invitation") & AuditLog::record_label.eq(&s.beta_user.email))
        .first_or_fail()
        .await?;
    assert_eq!(invited.user_name, "Ada Admin");
    assert_eq!(invited.company_id, Some(s.alpha.id));
    assert!(entries("user", s.beta_user.id).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_overrides_only_save_gives_one_entry(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "granted": ["audit:view", "stock-movements:adjust"], "denied": [] }))
        .await
        .assert_redirect();
    let logs = entries("user", s.alpha_user.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].event, "user.access_changed");
    assert_eq!(logs[0].changes.0.len(), 1);
    assert_eq!(logs[0].changes.0[0].field, "Overrides");
    assert_eq!(logs[0].changes.0[0].old, None);

    // Same overrides sent again, in another order: nothing changes, nothing is written.
    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "granted": ["stock-movements:adjust", "audit:view"], "denied": [] }))
        .await
        .assert_redirect();
    assert_eq!(entries("user", s.alpha_user.id).await?.len(), 1);

    // Clearing them is logged with the old value and an empty new one.
    app.put(format!("/alpha/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&admin)
        .json(json!({ "granted": [], "denied": [] }))
        .await
        .assert_redirect();
    let logs = entries("user", s.alpha_user.id).await?;
    assert_eq!(logs.len(), 2);
    assert_eq!(logs[1].changes.0[0].new, None);
    assert_eq!(logs[1].changes.0[0].old, logs[0].changes.0[0].new);

    Ok(())
}

#[laravel::test]
async fn groups_and_overrides_saved_together_give_one_entry(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let sales = group(&s.alpha, "sales_manager").await?;
    let overrides: BTreeMap<Permission, bool> = [(Permission::AuditView, true)].into_iter().collect();

    audit::transaction(async || {
        access::set_user_groups(&s.alpha, &s.alpha_user, &[sales.id]).await?;
        access::set_overrides(&s.alpha, &s.alpha_user, &overrides).await
    })
    .await?;

    let logs = entries("user", s.alpha_user.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].event, "user.access_changed");
    assert_eq!(
        logs[0].changes.0,
        vec![
            change("Groups", None, Some("Sales: Manager")),
            change("Overrides", None, Some("Granted: View the audit log")),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn bulk_assign_logs_only_the_people_whose_groups_changed(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let other = create!(User::factory() { name: "Olive Other" }).await?;
    join(&s.alpha, &other).await?;
    put_in_groups(&s.alpha, &other, &["viewer"]).await?;
    let viewer = group(&s.alpha, "viewer").await?;

    app.post("/alpha/settings/group-assignments")
        .acting_as(&admin)
        .json(json!({ "user_ids": [s.alpha_user.id, other.id], "group_id": viewer.id, "action": "add" }))
        .await
        .assert_redirect();
    assert_eq!(entries("user", s.alpha_user.id).await?.len(), 1);
    assert_eq!(entries("user", other.id).await?.len(), 0, "already in the group");

    app.post("/alpha/settings/group-assignments")
        .acting_as(&admin)
        .json(json!({ "user_ids": [s.alpha_user.id, other.id], "group_id": viewer.id, "action": "remove" }))
        .await
        .assert_redirect();
    let mine = entries("user", s.alpha_user.id).await?;
    assert_eq!(mine.len(), 2);
    assert_eq!(mine[1].changes.0, vec![change("Groups", Some("Viewer"), None)]);
    let theirs = entries("user", other.id).await?;
    assert_eq!(theirs.len(), 1);
    assert_eq!(theirs[0].changes.0, vec![change("Groups", Some("Viewer"), None)]);

    Ok(())
}

#[laravel::test]
async fn a_refused_bulk_remove_leaves_no_entry(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let administrators = group(&s.alpha, "settings_admin").await?;
    let before = AuditLog::query().count().await?;

    app.post("/alpha/settings/group-assignments")
        .acting_as(&admin)
        .json(json!({ "user_ids": [admin.id], "group_id": administrators.id, "action": "remove" }))
        .await
        .assert_invalid(&["groups"]);
    assert_eq!(AuditLog::query().count().await?, before);

    Ok(())
}

#[laravel::test]
async fn group_member_changes_show_on_the_members_history(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let inventory = group(&s.alpha, "inventory_user").await?;

    app.post(format!("/alpha/settings/groups/{}/members", inventory.id))
        .acting_as(&admin)
        .json(json!({ "user_id": s.alpha_user.id }))
        .await
        .assert_redirect();
    let logs = entries("user", s.alpha_user.id).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].changes.0, vec![change("Groups", None, Some("Inventory: User"))]);

    // Adding again is refused and writes nothing.
    app.post(format!("/alpha/settings/groups/{}/members", inventory.id))
        .acting_as(&admin)
        .json(json!({ "user_id": s.alpha_user.id }))
        .await
        .assert_invalid(&["user_id"]);
    assert_eq!(entries("user", s.alpha_user.id).await?.len(), 1);

    app.delete(format!(
        "/alpha/settings/groups/{}/members/{}",
        inventory.id, s.alpha_user.id
    ))
    .acting_as(&admin)
    .json(json!({}))
    .await
    .assert_redirect();
    let logs = entries("user", s.alpha_user.id).await?;
    assert_eq!(logs.len(), 2);
    assert_eq!(logs[1].changes.0, vec![change("Groups", Some("Inventory: User"), None)]);

    Ok(())
}

#[laravel::test]
async fn deleting_a_group_shows_on_its_members_history(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(json!({ "name": "Auditor", "app": null, "permissions": ["audit:view"], "implies": [] }))
        .await
        .assert_redirect();
    let auditor = Group::query()
        .filter(Group::company_id.eq(s.alpha.id) & Group::name.eq("Auditor"))
        .first_or_fail()
        .await?;
    app.post(format!("/alpha/settings/groups/{}/members", auditor.id))
        .acting_as(&admin)
        .json(json!({ "user_id": s.alpha_user.id }))
        .await
        .assert_redirect();
    assert_eq!(entries("user", s.alpha_user.id).await?.len(), 1);

    app.delete(format!("/alpha/settings/groups/{}", auditor.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect();

    let deleted = entries("group", auditor.id).await?.pop().expect("group entry");
    assert_eq!(deleted.event, "deleted");
    assert_eq!(deleted.user_name, "Ada Admin");
    assert!(deleted.changes.0.contains(&change("Name", Some("Auditor"), None)));

    // The member lost the group's permissions: their history must say so.
    let logs = entries("user", s.alpha_user.id).await?;
    assert_eq!(
        logs.len(),
        2,
        "deleting a group a user is in leaves no entry on the user's history"
    );
    assert_eq!(logs[1].changes.0, vec![change("Groups", Some("Auditor"), None)]);

    Ok(())
}

#[laravel::test]
async fn including_groups_is_logged_by_name_not_id(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let viewer = group(&s.alpha, "viewer").await?;
    let inventory = group(&s.alpha, "inventory_user").await?;
    let sales = group(&s.alpha, "sales_manager").await?;
    let permissions = viewer
        .permissions()
        .get()
        .await?
        .into_iter()
        .map(|p| p.permission)
        .collect::<Vec<_>>();

    app.put(format!("/alpha/settings/groups/{}", viewer.id))
        .acting_as(&admin)
        .json(json!({ "name": "Viewer", "app": null, "permissions": permissions, "implies": [inventory.id, sales.id] }))
        .await
        .assert_redirect();

    let log = entries("group", viewer.id).await?.pop().expect("entry");
    assert_eq!(log.event, "group.changed");
    assert_eq!(
        log.changes.0,
        vec![change("Includes", None, Some("Inventory: User, Sales: Manager"))]
    );
    for field in &log.changes.0 {
        for value in [&field.old, &field.new].into_iter().flatten() {
            assert!(value.parse::<i64>().is_err(), "raw id {value} in {}", field.field);
        }
    }

    Ok(())
}

#[laravel::test]
async fn truncate_on_the_log_is_refused(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    system_entry(&s.alpha, "updated", "Alpha").await?;
    let before = AuditLog::query().count().await?;

    let truncated = db::transaction(async |_| db::query!("TRUNCATE audit_logs").statement().await).await;
    let message = truncated.expect_err("TRUNCATE audit_logs must be refused").to_string();
    assert!(message.contains("append-only"), "{message}");

    let one_row = db::transaction(async |_| {
        db::query!("DELETE FROM audit_logs WHERE id = (SELECT max(id) FROM audit_logs)")
            .delete()
            .await
    })
    .await;
    assert!(one_row.is_err(), "deleting a single row must be refused");
    assert_eq!(AuditLog::query().count().await?, before);

    Ok(())
}

// --- Admin -> Audit log page ------------------------------------------------------------------

#[laravel::test]
async fn the_audit_log_needs_audit_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    app.get("/alpha/settings/audit")
        .await
        .assert_redirect_contains("/login");
    app.get("/alpha/settings/audit")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    // users:view alone is not enough.
    let users_view: BTreeMap<Permission, bool> = [(Permission::UsersView, true)].into_iter().collect();
    db::transaction(async |_| access::set_overrides(&s.alpha, &s.alpha_user, &users_view).await).await?;
    app.get("/alpha/settings/audit")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    let audit_view: BTreeMap<Permission, bool> = [(Permission::AuditView, true)].into_iter().collect();
    db::transaction(async |_| access::set_overrides(&s.alpha, &s.alpha_user, &audit_view).await).await?;
    app.get("/alpha/settings/audit")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/audit/Index");

    // A denial wins over the Administrator group.
    let admin = admin_of(&s.alpha).await?;
    let denied: BTreeMap<Permission, bool> = [(Permission::AuditView, false)].into_iter().collect();
    db::transaction(async |_| access::set_overrides(&s.alpha, &admin, &denied).await).await?;
    app.get("/alpha/settings/audit")
        .acting_as(&admin)
        .await
        .assert_forbidden();

    // Super admins can open any company's log.
    let root = User::factory().super_admin().create().await?;
    app.get("/beta/settings/audit")
        .acting_as(&root)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/audit/Index");

    Ok(())
}

#[laravel::test]
async fn another_companys_log_cannot_be_reached_or_filtered_in(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let alpha_admin = admin_of(&s.alpha).await?;
    let beta_admin = admin_of(&s.beta).await?;
    system_entry(&s.beta, "beta.secret", "Beta secret").await?;
    let beta_viewer = group(&s.beta, "viewer").await?;
    app.put(format!("/beta/settings/users/{}/groups", s.beta_user.id))
        .acting_as(&beta_admin)
        .json(json!({ "group_ids": [beta_viewer.id] }))
        .await
        .assert_redirect();

    support::assert_cannot_reach(&app, &alpha_admin, "/beta/settings/audit").await;
    support::assert_cannot_reach(&app, &alpha_admin, "/beta/settings/audit?event=beta.secret").await;

    let alpha_count = company_log_count(&s.alpha).await?;
    let beta_ids = [beta_admin.id.to_string(), s.beta_user.id.to_string()];
    let tampered = [
        format!("/alpha/settings/audit?company_id={}", s.beta.id),
        format!("/alpha/settings/audit?company={}", s.beta.code),
        "/alpha/settings/audit?event=beta.secret".to_owned(),
        "/alpha/settings/audit?record_type=company".to_owned(),
        format!("/alpha/settings/audit?user={}", beta_admin.id),
        format!("/alpha/settings/audit?user={}&record_type=user", s.beta_user.id),
        "/alpha/settings/audit?event=user.access_changed".to_owned(),
        "/alpha/settings/audit?page=2".to_owned(),
    ];
    for url in tampered {
        let page = app.get(&url).acting_as(&alpha_admin).await.assert_ok().assert_inertia();
        page.satisfies("entries.data", |rows: Vec<serde_json::Value>| {
            rows.iter()
                .all(|row| row["recordLabel"] != "Beta secret" && row["event"] != "beta.secret")
                && rows.iter().all(|row| row["recordLabel"] != s.beta_user.name.as_str())
        })
        .satisfies("entries.data", |rows: Vec<serde_json::Value>| {
            rows.len() as u64 <= alpha_count
        })
        .satisfies("events", |events: Vec<String>| {
            !events.contains(&"beta.secret".to_owned())
        })
        .satisfies("users", |users: Vec<serde_json::Value>| {
            users
                .iter()
                .filter_map(|u| u["value"].as_str())
                .all(|id| id != beta_ids[0] && id != beta_ids[1])
        });
    }

    app.get(format!("/alpha/settings/audit?user={}", beta_admin.id))
        .acting_as(&alpha_admin)
        .await
        .assert_inertia()
        .has_count("entries.data", 0);

    Ok(())
}

#[laravel::test]
async fn the_audit_log_filters_by_user_event_and_record_type(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ada = admin_of(&s.alpha).await?;
    let bob = create!(User::factory() { name: "Bob Boss" }).await?;
    join(&s.alpha, &bob).await?;
    put_in_groups(&s.alpha, &bob, &["settings_admin"]).await?;
    let viewer = group(&s.alpha, "viewer").await?;

    app.put(format!("/alpha/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&ada)
        .json(json!({ "group_ids": [viewer.id] }))
        .await
        .assert_redirect();
    app.post("/alpha/settings/groups")
        .acting_as(&bob)
        .json(json!({ "name": "Auditor", "app": null, "permissions": ["audit:view"], "implies": [] }))
        .await
        .assert_redirect();

    app.get(format!("/alpha/settings/audit?user={}", bob.id))
        .acting_as(&ada)
        .await
        .assert_inertia()
        .has_count("entries.data", 1)
        .equals("entries.data.0.userName", "Bob Boss")
        .equals("entries.data.0.event", "created")
        .equals("entries.data.0.recordLabel", "Auditor");

    app.get(format!("/alpha/settings/audit?user={}", ada.id))
        .acting_as(&ada)
        .await
        .assert_inertia()
        .has_count("entries.data", 1)
        .equals("entries.data.0.event", "user.access_changed");

    app.get("/alpha/settings/audit?record_type=user")
        .acting_as(&ada)
        .await
        .assert_inertia()
        .has_count("entries.data", 1)
        .equals("entries.data.0.recordType", "user")
        .equals("filters.record_type", "user");

    app.get("/alpha/settings/audit?event=created&record_type=group")
        .acting_as(&ada)
        .await
        .assert_inertia()
        .satisfies("entries.data", |rows: Vec<serde_json::Value>| {
            !rows.is_empty()
                && rows
                    .iter()
                    .all(|row| row["event"] == "created" && row["recordType"] == "group")
        });

    // Filter options come from this company.
    app.get("/alpha/settings/audit")
        .acting_as(&ada)
        .await
        .assert_inertia()
        .satisfies("events", |events: Vec<String>| {
            events.contains(&"user.access_changed".to_owned()) && events.contains(&"created".to_owned())
        })
        .satisfies("recordTypes", |types: Vec<String>| {
            types.contains(&"user".to_owned()) && types.contains(&"group".to_owned())
        })
        .satisfies("users", |users: Vec<serde_json::Value>| {
            users.iter().any(|u| u["label"] == "Bob Boss")
        });

    Ok(())
}

#[laravel::test]
async fn the_audit_log_filters_by_date_in_the_companys_timezone(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    // 10:00 UTC on 1 June is 18:00 in Manila; 17:00 UTC is already 2 June 01:00 there.
    app.travel_to("2026-06-01T10:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    system_entry(&s.alpha, "test.first", "First").await?;
    app.travel_to("2026-06-01T17:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    system_entry(&s.alpha, "test.second", "Second").await?;
    app.travel_to("2026-06-03T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());

    let labels = |from: &str, to: &str| format!("/alpha/settings/audit?event=&from={from}&to={to}");
    let only = |rows: Vec<serde_json::Value>| -> Vec<String> {
        rows.into_iter()
            .filter(|r| r["event"].as_str().unwrap_or_default().starts_with("test."))
            .map(|r| r["recordLabel"].as_str().unwrap().to_owned())
            .collect()
    };

    let page = app
        .get(labels("2026-06-01", "2026-06-01"))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    page.satisfies("entries.data", |rows: Vec<serde_json::Value>| {
        only(rows) == vec!["First"]
    });

    let page = app
        .get(labels("2026-06-02", "2026-06-02"))
        .acting_as(&admin)
        .await
        .assert_inertia();
    page.satisfies("entries.data", |rows: Vec<serde_json::Value>| {
        only(rows) == vec!["Second"]
    });

    let page = app
        .get(labels("2026-06-01", "2026-06-02"))
        .acting_as(&admin)
        .await
        .assert_inertia();
    page.satisfies("entries.data", |rows: Vec<serde_json::Value>| {
        only(rows) == vec!["Second", "First"]
    });

    // Only `from`, only `to`, and a range that ends before it starts.
    app.get("/alpha/settings/audit?from=2026-06-02")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .satisfies("entries.data", |rows: Vec<serde_json::Value>| {
            only(rows) == vec!["Second"]
        });
    app.get("/alpha/settings/audit?to=2026-06-01")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .satisfies("entries.data", |rows: Vec<serde_json::Value>| {
            only(rows) == vec!["First"]
        });
    app.get("/alpha/settings/audit?from=2026-06-02&to=2026-06-01")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("entries.data", 0);

    Ok(())
}

#[laravel::test]
async fn bad_or_extreme_filters_still_show_the_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    for url in [
        "/alpha/settings/audit?user=abc&from=yesterday&to=2026-13-45&page=-1",
        "/alpha/settings/audit?event=%27%3B%20DROP%20TABLE%20audit_logs%3B--",
        "/alpha/settings/audit?page=999999",
        "/alpha/settings/audit?user=99999999999999999999",
        "/alpha/settings/audit?from=0001-01-01",
    ] {
        let response = app.get(url).acting_as(&admin).await;
        assert_eq!(response.status().as_u16(), 200, "{url}");
    }

    let long = "x".repeat(65);
    app.get(format!("/alpha/settings/audit?event={long}"))
        .acting_as(&admin)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn the_last_day_of_the_calendar_as_to_date_does_not_error(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;

    let response = app.get("/alpha/settings/audit?to=9999-12-31").acting_as(&admin).await;
    assert_eq!(
        response.status().as_u16(),
        200,
        "?to=9999-12-31 must not be a server error"
    );

    Ok(())
}

#[laravel::test]
async fn the_audit_log_paginates_by_50_and_keeps_its_filters(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    for n in 0..51 {
        system_entry(&s.alpha, "test.page", &format!("Entry {n}")).await?;
    }

    let first = app
        .get("/alpha/settings/audit?event=test.page")
        .acting_as(&admin)
        .await
        .assert_inertia();
    first
        .has_count("entries.data", 50)
        .missing("entries.total")
        .equals("entries.data.0.recordLabel", "Entry 50")
        .satisfies("entries.next_page_url", |url: String| {
            url.contains("event=test.page") && url.contains("cursor=")
        });
    let next = first
        .prop("entries.next_page_url")
        .and_then(|url| url.as_str())
        .unwrap();
    let next = &next[next.find("/alpha/").unwrap()..];

    app.get(next)
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("entries.data", 1)
        .equals("entries.data.0.recordLabel", "Entry 0")
        .equals("entries.next_page_url", serde_json::Value::Null);

    Ok(())
}

// --- History panels --------------------------------------------------------------------------

#[laravel::test]
async fn a_users_history_in_one_company_never_shows_another_companys_entries(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let alpha_admin = admin_of(&s.alpha).await?;
    let beta_admin = admin_of(&s.beta).await?;
    join(&s.beta, &s.alpha_user).await?;
    let alpha_viewer = group(&s.alpha, "viewer").await?;
    let beta_sales = group(&s.beta, "sales_manager").await?;

    app.put(format!("/alpha/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&alpha_admin)
        .json(json!({ "group_ids": [alpha_viewer.id] }))
        .await
        .assert_redirect();
    app.put(format!("/beta/settings/users/{}/groups", s.alpha_user.id))
        .acting_as(&beta_admin)
        .json(json!({ "group_ids": [beta_sales.id] }))
        .await
        .assert_redirect();
    app.put(format!("/beta/settings/users/{}/overrides", s.alpha_user.id))
        .acting_as(&beta_admin)
        .json(json!({ "granted": ["audit:view"], "denied": [] }))
        .await
        .assert_redirect();
    assert_eq!(entries("user", s.alpha_user.id).await?.len(), 3);

    let page = app
        .get(format!("/alpha/settings/users/{}", s.alpha_user.id))
        .acting_as(&alpha_admin)
        .await
        .assert_inertia();
    page.load_deferred_props()
        .await
        .has_count("history", 1)
        .equals("history.0.changes.0.new", "Viewer")
        .equals("history.0.userName", "Ada Admin");

    let page = app
        .get(format!("/beta/settings/users/{}", s.alpha_user.id))
        .acting_as(&beta_admin)
        .await
        .assert_inertia();
    page.load_deferred_props().await.has_count("history", 2);

    Ok(())
}

#[laravel::test]
async fn another_companys_group_and_user_pages_cannot_be_reached(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let alpha_admin = admin_of(&s.alpha).await?;
    let beta_viewer = group(&s.beta, "viewer").await?;

    support::assert_cannot_reach(
        &app,
        &alpha_admin,
        &format!("/alpha/settings/groups/{}", beta_viewer.id),
    )
    .await;
    support::assert_cannot_reach(&app, &alpha_admin, &format!("/beta/settings/groups/{}", beta_viewer.id)).await;
    support::assert_cannot_reach(&app, &alpha_admin, &format!("/alpha/settings/users/{}", s.beta_user.id)).await;

    Ok(())
}

#[laravel::test]
async fn the_history_panel_needs_the_pages_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha).await?;
    let viewer = group(&s.alpha, "viewer").await?;

    // No users:view: the user page, and so its history, is refused.
    app.get(format!("/alpha/settings/users/{}", admin.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    // No roles:manage: the group page, and so its history, is refused.
    app.get(format!("/alpha/settings/groups/{}", viewer.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    Ok(())
}
