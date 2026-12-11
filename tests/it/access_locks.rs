//! The company's access lock (`access::lock_access`) against a real database: saves that change
//! groups, members or overrides run one after the other, and each checks what the others left.
//! Ignored in the normal run (every other test shares one connection inside a transaction that
//! never commits); `scripts/check-stock-locks.sh` runs it on the same throwaway database as the
//! stock locks.
//!
//! Step 1 runs once; steps 2–4 repeat for 20 rounds, because a race that loses only now and then
//! must show up in one run.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::support::join;
use app::access::{self, ApprovalLimit, Permission};
use app::audit;
use app::models::{AuditLog, Company, Group, GroupPermission, PermissionOverride, User};
use app::testing;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::task;
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const ROUNDS: usize = 20;
/// How long step 1 holds the access lock.
const HOLD: Duration = Duration::from_millis(800);
/// How long step 1 waits for the holder to take the lock.
const LOCK_DEADLINE: Duration = Duration::from_secs(10);

const VIEW: Permission = Permission::PurchaseOrdersView;
const APPROVE: Permission = Permission::PurchaseOrdersApprove;

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

async fn custom_group(
    company: &Company,
    name: String,
    permissions: &[Permission],
    limit: Option<&str>,
) -> laravel::Result<Group> {
    audit::transaction(async || {
        let group = create!(Group {
            company_id: company.id,
            name: name,
            app: Some("purchase"),
            level: 9,
            po_approval_limit: limit.map(d),
        })
        .await?;
        access::set_group_permissions(&group, permissions).await?;
        Ok(group)
    })
    .await
}

fn group_form(name: &str, permissions: &[Permission]) -> Value {
    json!({
        "name": name,
        "app": "purchase",
        "level": 9,
        "permissions": permissions.iter().map(|p| p.name()).collect::<Vec<_>>(),
        "implies": [],
        "po_approval_limit": null,
    })
}

/// A member of the company with these groups.
async fn member(company: &Company, name: &str, email: &str, groups: &[&Group]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(company, &user).await?;
    for group in groups {
        audit::transaction(async || access::add_to_group(group, &user).await).await?;
    }
    Ok(user)
}

async fn is_in(group: &Group, user: &User) -> laravel::Result<bool> {
    group.users().query().filter(User::id.eq(user.id)).exists().await
}

/// Starts a transaction holding the company's access lock for [`HOLD`], and returns once it has it.
async fn hold_the_lock(company: &Company, editor: &User) -> tokio::task::JoinHandle<laravel::Result<()>> {
    let locked = Arc::new(AtomicBool::new(false));
    let holder = {
        let (locked, company, editor) = (Arc::clone(&locked), company.clone(), editor.clone());
        task::spawn(audit::transaction(async move || {
            access::lock_access(&company, &editor, Permission::UsersManage).await?;
            locked.store(true, Ordering::SeqCst);
            task::sleep(HOLD).await;
            Ok(())
        }))
    };
    let deadline = Instant::now() + LOCK_DEADLINE;
    while !locked.load(Ordering::SeqCst) {
        assert!(!holder.is_finished(), "the holder ended without taking the lock");
        assert!(Instant::now() < deadline, "the holder never took the lock");
        task::sleep(Duration::from_millis(5)).await;
    }
    holder
}

/// Sends `request` (by `revokee`) while another transaction holds the company's access lock and,
/// before committing, takes `permission` away from `revokee` with a denying override. The
/// request's own `authorize` ran before that and passed; returns its status, which must come from
/// the check under the lock.
async fn revoked_while_waiting(
    company: &Company,
    holder: &User,
    revokee: &User,
    permission: Permission,
    request: TestRequest,
) -> laravel::Result<u16> {
    let locked = Arc::new(AtomicBool::new(false));
    let revoking = {
        let (locked, company, holder, revokee_id) = (Arc::clone(&locked), company.clone(), holder.clone(), revokee.id);
        task::spawn(audit::transaction(async move || {
            access::lock_access(&company, &holder, Permission::UsersManage).await?;
            locked.store(true, Ordering::SeqCst);
            // Long enough for the request to get past `authorize` and wait for the lock.
            task::sleep(HOLD).await;
            create!(PermissionOverride {
                company_id: company.id,
                user_id: revokee_id,
                permission: permission.name(),
                granted: false,
            })
            .await?;
            Ok(())
        }))
    };
    let deadline = Instant::now() + LOCK_DEADLINE;
    while !locked.load(Ordering::SeqCst) {
        assert!(!revoking.is_finished(), "the holder ended without taking the lock");
        assert!(Instant::now() < deadline, "the holder never took the lock");
        task::sleep(Duration::from_millis(5)).await;
    }
    let response = request.await;
    revoking.await.expect("the task ran")?;
    Ok(response.status().as_u16())
}

/// Whether the group's name is in a "Groups" history value ("Administration: Administrator, Purchase: G 1").
fn names_group(value: Option<&str>, full_name: &str) -> bool {
    value.is_some_and(|names| names.split(", ").any(|name| name == full_name))
}

/// Replays, in commit order, the history of `group`'s permissions and of `user`'s groups, and
/// fails if `user` was ever put in `group` while it gave approving. Saves run one at a time under
/// the access lock and write their history just before committing, so entry ids follow the order
/// the saves committed in.
async fn never_joined_while_approving(group: &Group, user: &User, round: usize) -> laravel::Result<()> {
    let full_name = group.full_name();
    let entries = AuditLog::query()
        .filter(
            (AuditLog::record_type.eq("group") & AuditLog::record_id.eq(group.id))
                | (AuditLog::record_type.eq("user") & AuditLog::record_id.eq(user.id)),
        )
        .order_by(AuditLog::id)
        .get()
        .await?;
    // `custom_group`'s own Permissions entry comes first and sets where it starts.
    let mut approves = false;
    for entry in entries {
        for change in &entry.changes.0 {
            match (entry.record_type.as_str(), change.field.as_str()) {
                ("group", "Permissions") => {
                    approves = change
                        .new
                        .as_deref()
                        .is_some_and(|labels| labels.split(", ").any(|label| label == APPROVE.label()));
                }
                ("user", "Groups") => {
                    let joined = !names_group(change.old.as_deref(), &full_name)
                        && names_group(change.new.as_deref(), &full_name);
                    assert!(
                        !(joined && approves),
                        "round {round}: the limited editor joined {full_name} while it approved without a limit"
                    );
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// The status and body of a finished request task.
async fn outcome(handle: tokio::task::JoinHandle<(u16, String)>) -> (u16, String) {
    handle.await.expect("the task ran")
}

#[laravel::test(app = testing::real_database)]
#[ignore = "needs a real database: run scripts/check-stock-locks.sh"]
async fn access_saves_queue_up_on_a_real_database(app: Application) -> laravel::Result<()> {
    testing::ensure_throwaway_database().await?;
    let company = create!(Company::factory() { name: "Access locks", code: "acl" }).await?;
    access::create_default_groups(&company).await?;
    let administrators = Group::query()
        .filter(Group::company_id.eq(company.id) & Group::key.eq(access::ADMINISTRATOR))
        .first_or_fail()
        .await?;
    // An Administrator who may approve up to 50,000, so never join a group approving without a limit.
    let heads = custom_group(&company, "Heads".to_owned(), &[VIEW, APPROVE], Some("50000")).await?;
    let editor = member(
        &company,
        "Lock Editor",
        "access-locks@flux.test",
        &[&administrators, &heads],
    )
    .await?;
    // A second Administrator who may approve without a limit, so may give it.
    let chiefs = custom_group(&company, "Chiefs".to_owned(), &[VIEW, APPROVE], None).await?;
    let boss = member(
        &company,
        "Lock Boss",
        "access-boss@flux.test",
        &[&administrators, &chiefs],
    )
    .await?;
    let mo = member(&company, "Mo Member", "access-member@flux.test", &[]).await?;
    let own_limit = Some(ApprovalLimit::UpTo(d("50000")));

    // (1) A group save, a member save and an override save each wait while another transaction
    // holds the company's access lock.
    let target = custom_group(&company, "Big buyers".to_owned(), &[VIEW, APPROVE], None).await?;
    let viewers = custom_group(&company, "Viewers".to_owned(), &[VIEW], None).await?;
    // Requests are sent when awaited, so these are only built here.
    let saves = [
        (
            "group save",
            app.put(format!("/acl/settings/groups/{}", target.id))
                .acting_as(&editor)
                .json(group_form("Bigger buyers", &[VIEW, APPROVE])),
        ),
        (
            "member save",
            app.post(format!("/acl/settings/groups/{}/members", viewers.id))
                .acting_as(&editor)
                .json(json!({ "user_id": mo.id })),
        ),
        (
            "override save",
            app.put(format!("/acl/settings/users/{}/overrides", mo.id))
                .acting_as(&editor)
                .json(json!({ "granted": [], "denied": [VIEW.name()] })),
        ),
    ];
    for (what, save) in saves {
        let holder = hold_the_lock(&company, &editor).await;
        let started = Instant::now();
        save.await.assert_redirect();
        let waited = started.elapsed();
        holder.await.expect("the task ran")?;
        assert!(waited >= HOLD / 2, "the {what} didn't wait for the lock: {waited:?}");
    }
    assert!(is_in(&viewers, &mo).await?);

    // An editor whose right is taken away while their save waits for the lock is refused (403)
    // by the check under it, though the handler's own check before the lock passed.
    let group_editor = member(&company, "Rita Revoked", "access-roles@flux.test", &[&administrators]).await?;
    let status = revoked_while_waiting(
        &company,
        &boss,
        &group_editor,
        Permission::RolesManage,
        app.put(format!("/acl/settings/groups/{}", viewers.id))
            .acting_as(&group_editor)
            .json(group_form("Renamed viewers", &[VIEW])),
    )
    .await?;
    assert_eq!(status, 403, "a group save");
    assert_eq!(Group::find_or_fail(viewers.id).await?.name, "Viewers");

    let member_editor = member(&company, "Uma Revoked", "access-users@flux.test", &[&administrators]).await?;
    let status = revoked_while_waiting(
        &company,
        &boss,
        &member_editor,
        Permission::UsersManage,
        app.post(format!("/acl/settings/groups/{}/members", viewers.id))
            .acting_as(&member_editor)
            .json(json!({ "user_id": boss.id })),
    )
    .await?;
    assert_eq!(status, 403, "a member save");
    assert!(!is_in(&viewers, &boss).await?);

    for round in 1..=ROUNDS {
        // (2) The race from the security review, by one editor: save the unlimited group
        // unchanged, strip its approving, and join it, all at once. Whatever order they land in,
        // the editor never ends up in a group approving without a limit.
        let name = format!("Big buyers {round}");
        let target = custom_group(&company, name.clone(), &[VIEW, APPROVE], None).await?;
        let put = |permissions: &'static [Permission]| {
            let (app, editor, name) = (app.clone(), editor.clone(), name.clone());
            let url = format!("/acl/settings/groups/{}", target.id);
            task::spawn(async move {
                let response = app
                    .put(url)
                    .acting_as(&editor)
                    .json(group_form(&name, permissions))
                    .await;
                (response.status().as_u16(), response.text())
            })
        };
        let joining = {
            let (app, editor) = (app.clone(), editor.clone());
            let url = format!("/acl/settings/groups/{}/members", target.id);
            task::spawn(async move {
                let response = app
                    .post(url)
                    .acting_as(&editor)
                    .json(json!({ "user_id": editor.id }))
                    .await;
                (response.status().as_u16(), response.text())
            })
        };
        let unchanged = put(&[VIEW, APPROVE]);
        let stripped = put(&[VIEW]);
        for (what, handle) in [("unchanged", unchanged), ("stripped", stripped), ("joining", joining)] {
            let (status, body) = outcome(handle).await;
            assert!(
                matches!(status, 302 | 303 | 422),
                "round {round}: {what} gave {status} {body}"
            );
        }
        let approves = GroupPermission::query()
            .filter(GroupPermission::group_id.eq(target.id) & GroupPermission::permission.eq(APPROVE.name()))
            .exists()
            .await?;
        assert!(
            !(approves && is_in(&target, &editor).await?),
            "round {round}: the editor joined a group approving without a limit"
        );
        never_joined_while_approving(&target, &editor, round).await?;
        audit::transaction(async || access::remove_from_group(&target, &editor).await).await?;
        assert_eq!(
            access::fresh_grants(company.id, editor.id)
                .await?
                .po_approval_limit()
                .cloned(),
            own_limit,
            "round {round}"
        );

        // (3) Two editors: the unlimited one strips approving from G and gives it back, while
        // the limited one joins G from the group page and from their own Access rights tab. The
        // limited one only ever gets in while G doesn't approve (the boss may then give it back:
        // that is the boss's own call).
        let name = format!("G {round}");
        let g = custom_group(&company, name.clone(), &[VIEW, APPROVE], None).await?;
        let flipping = {
            let (app, boss, name) = (app.clone(), boss.clone(), name.clone());
            let url = format!("/acl/settings/groups/{}", g.id);
            task::spawn(async move {
                for permissions in [&[VIEW][..], &[VIEW, APPROVE][..]] {
                    let response = app
                        .put(&url)
                        .acting_as(&boss)
                        .json(group_form(&name, permissions))
                        .await;
                    let status = response.status().as_u16();
                    if !matches!(status, 302 | 303) {
                        return (status, response.text());
                    }
                }
                (302, String::new())
            })
        };
        let by_group_page = {
            let (app, editor) = (app.clone(), editor.clone());
            let url = format!("/acl/settings/groups/{}/members", g.id);
            task::spawn(async move {
                let response = app
                    .post(url)
                    .acting_as(&editor)
                    .json(json!({ "user_id": editor.id }))
                    .await;
                (response.status().as_u16(), response.text())
            })
        };
        let by_access_rights = {
            let (app, editor) = (app.clone(), editor.clone());
            let url = format!("/acl/settings/users/{}/groups", editor.id);
            let group_ids = [administrators.id, heads.id, g.id];
            task::spawn(async move {
                let response = app
                    .put(url)
                    .acting_as(&editor)
                    .json(json!({ "group_ids": group_ids }))
                    .await;
                (response.status().as_u16(), response.text())
            })
        };
        let (status, body) = outcome(flipping).await;
        assert!(
            matches!(status, 302 | 303),
            "round {round}: the boss got {status} {body}"
        );
        for (what, handle) in [("group page", by_group_page), ("access rights", by_access_rights)] {
            let (status, body) = outcome(handle).await;
            assert!(
                matches!(status, 302 | 303 | 422),
                "round {round}: joining from the {what} gave {status} {body}"
            );
        }
        never_joined_while_approving(&g, &editor, round).await?;
        audit::transaction(async || access::remove_from_group(&g, &editor).await).await?;
        assert_eq!(
            access::fresh_grants(company.id, editor.id)
                .await?
                .po_approval_limit()
                .cloned(),
            own_limit,
            "round {round}"
        );

        // (4) A group deleted while someone joins it: refused (404 or 422), never a server error
        // from the foreign key.
        let doomed = custom_group(&company, format!("Doomed {round}"), &[VIEW], None).await?;
        let deleting = {
            let (app, boss) = (app.clone(), boss.clone());
            let url = format!("/acl/settings/groups/{}", doomed.id);
            task::spawn(async move {
                let response = app.delete(url).acting_as(&boss).await;
                (response.status().as_u16(), response.text())
            })
        };
        let adding = {
            let (app, editor, mo_id) = (app.clone(), editor.clone(), mo.id);
            let url = format!("/acl/settings/groups/{}/members", doomed.id);
            task::spawn(async move {
                let response = app.post(url).acting_as(&editor).json(json!({ "user_id": mo_id })).await;
                (response.status().as_u16(), response.text())
            })
        };
        let setting = {
            let (app, editor, mo_id) = (app.clone(), editor.clone(), mo.id);
            let url = format!("/acl/settings/users/{mo_id}/groups");
            let group_ids = [viewers.id, doomed.id];
            task::spawn(async move {
                let response = app
                    .put(url)
                    .acting_as(&editor)
                    .json(json!({ "group_ids": group_ids }))
                    .await;
                (response.status().as_u16(), response.text())
            })
        };
        let (status, body) = outcome(deleting).await;
        assert!(
            matches!(status, 302 | 303),
            "round {round}: deleting gave {status} {body}"
        );
        for (what, handle) in [("adding", adding), ("setting", setting)] {
            let (status, body) = outcome(handle).await;
            assert!(
                matches!(status, 302 | 303 | 404 | 422),
                "round {round}: {what} gave {status} {body}"
            );
        }
        assert!(Group::find(doomed.id).await?.is_none(), "round {round}");
    }

    Ok(())
}
