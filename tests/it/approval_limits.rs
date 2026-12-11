//! Purchase order approval limits on groups (Sprint 14 slice 4): who may set them, hand them out
//! through members and includes, and why an override can't grant approving.

use crate::support::{entries, group, join, member_in, two_companies};
use app::access::{self, Permission};
use app::audit;
use app::models::{Company, Group, GroupPermission, PermissionOverride, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// A custom Purchase group with these permissions and limit.
async fn custom_group(
    company: &Company,
    name: &str,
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

async fn add_to(group: &Group, user: &User) -> laravel::Result<()> {
    audit::transaction(async || access::add_to_group(group, user).await.map(|_| ())).await
}

const APPROVE: Permission = Permission::PurchaseOrdersApprove;
const VIEW: Permission = Permission::PurchaseOrdersView;

/// An Alpha Administrator who may approve purchase orders up to 50,000.00.
async fn admin_with_limit(company: &Company) -> laravel::Result<User> {
    let admin = member_in(company, "Ada Admin", "ada@limits.test", &[access::ADMINISTRATOR]).await?;
    let approvers = custom_group(company, "Approvers", &[VIEW, APPROVE], Some("50000")).await?;
    add_to(&approvers, &admin).await?;
    Ok(admin)
}

/// A super admin, with Alpha given an ordinary Administrator: a company without one refuses
/// every access change.
async fn super_admin(alpha: &Company) -> laravel::Result<User> {
    member_in(alpha, "Olga Owner", "olga@limits.test", &[access::ADMINISTRATOR]).await?;
    create!(User::factory() { name: "Sam Super", email: "sam@limits.test", is_super_admin: true }).await
}

fn names(permissions: &[Permission]) -> Vec<&'static str> {
    permissions.iter().map(|p| p.name()).collect()
}

/// The group form as React sends it.
fn group_form(name: &str, permissions: &[Permission], limit: Option<&str>) -> Value {
    json!({
        "name": name,
        "app": "purchase",
        "level": 9,
        "permissions": names(permissions),
        "implies": [],
        "po_approval_limit": limit,
    })
}

async fn reload(group: &Group) -> laravel::Result<Group> {
    Group::find_or_fail(group.id).await
}

const ABOVE_OWN: &str = "You can't give a PO approval limit above your own: 50,000.00.";
const NO_LIMIT: &str = "You can't give approving with no limit: your own limit is 50,000.00.";
const FROM_A_GROUP: &str = "Approving purchase orders comes from a group, with its limit.";

// ---------------------------------------------------------------------------------------------
// The group form
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_group_form_sets_and_logs_a_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], None).await?;

    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], Some("50000.00")))
        .await
        .assert_redirect();
    assert_eq!(reload(&buyers).await?.po_approval_limit, Some(d("50000")));

    let changes: Vec<Value> = entries("group", buyers.id)
        .await?
        .iter()
        .flat_map(|log| log.changes.0.iter())
        .filter(|change| change.field == "PO approval limit")
        .map(|change| json!([change.old, change.new]))
        .collect();
    assert_eq!(changes, [json!(["No limit", "50,000.00"])]);

    // The form loads it back as a string with 2 decimals.
    let response = app
        .get(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .await;
    response
        .assert_ok()
        .assert_inertia()
        .component("settings/groups/Form")
        .equals("poApprovalLimit", "50000.00");

    // Emptying it is no limit again.
    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], None))
        .await
        .assert_redirect();
    assert_eq!(reload(&buyers).await?.po_approval_limit, None);

    Ok(())
}

#[laravel::test]
async fn a_limit_is_money_with_two_decimals(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], None).await?;

    for bad in ["-1", "10.555", "1000000000000", "abc"] {
        app.put(format!("/alpha/settings/groups/{}", buyers.id))
            .acting_as(&admin)
            .json(group_form("Buyers", &[VIEW, APPROVE], Some(bad)))
            .await
            .assert_invalid(&["po_approval_limit"]);
    }
    assert_eq!(reload(&buyers).await?.po_approval_limit, None);

    Ok(())
}

#[laravel::test]
async fn an_admin_cant_set_a_limit_above_their_own_or_none(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], Some("10000")).await?;
    let url = format!("/alpha/settings/groups/{}", buyers.id);

    app.put(&url)
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], Some("100000")))
        .await
        .assert_invalid(&["po_approval_limit"])
        .assert_json_path("errors.po_approval_limit.0", ABOVE_OWN);
    app.put(&url)
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], None))
        .await
        .assert_invalid(&["po_approval_limit"])
        .assert_json_path("errors.po_approval_limit.0", NO_LIMIT);
    assert_eq!(reload(&buyers).await?.po_approval_limit, Some(d("10000")));

    // Up to their own is fine, exactly their own included.
    app.put(&url)
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], Some("50000")))
        .await
        .assert_redirect();
    assert_eq!(reload(&buyers).await?.po_approval_limit, Some(d("50000")));

    // A new group giving approve with no limit, or above theirs, is refused too.
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(group_form("Seniors", &[VIEW, APPROVE], None))
        .await
        .assert_invalid(&["po_approval_limit"]);
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(group_form("Seniors", &[VIEW, APPROVE], Some("50000.01")))
        .await
        .assert_invalid(&["po_approval_limit"]);
    assert!(
        !Group::query()
            .filter(Group::company_id.eq(s.alpha.id) & Group::name.eq("Seniors"))
            .exists()
            .await?
    );
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(group_form("Seniors", &[VIEW, APPROVE], Some("40000")))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn adding_approve_to_a_group_checks_its_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    // A limit on a group without approve gives nothing, so it isn't checked until approve comes.
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW], Some("90000")).await?;
    let url = format!("/alpha/settings/groups/{}", buyers.id);

    app.put(&url)
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], Some("90000")))
        .await
        .assert_invalid(&["po_approval_limit"]);
    let permissions = buyers.permissions().pluck(GroupPermission::permission).await?;
    assert_eq!(permissions, ["purchase-orders:view"]);

    app.put(&url)
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], Some("30000")))
        .await
        .assert_redirect();
    assert!(
        access::permissions_given_by(s.alpha.id, &[buyers.id])
            .await?
            .contains(&APPROVE)
    );

    Ok(())
}

#[laravel::test]
async fn what_a_group_already_gives_may_stay(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let managers = group(&s.alpha, "purchase_manager").await?;
    let permissions: Vec<String> = managers.permissions().pluck(GroupPermission::permission).await?;

    // Purchase: Manager approves with no limit; renaming it leaves that alone, so it's allowed.
    let implies: Vec<i64> = managers.implies().get().await?.iter().map(|g| g.id).collect();
    app.put(format!("/alpha/settings/groups/{}", managers.id))
        .acting_as(&admin)
        .json(json!({
            "name": "Head buyers",
            "app": "purchase",
            "level": managers.level,
            "permissions": permissions,
            "implies": implies,
            "po_approval_limit": null,
        }))
        .await
        .assert_redirect();
    assert_eq!(reload(&managers).await?.name, "Head buyers");

    Ok(())
}

#[laravel::test]
async fn an_admin_who_cant_approve_cant_change_an_approving_groups_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = member_in(&s.alpha, "Ada Admin", "ada@limits.test", &[access::ADMINISTRATOR]).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], Some("10000")).await?;

    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], Some("5000")))
        .await
        .assert_invalid(&["po_approval_limit"])
        .assert_json_path(
            "errors.po_approval_limit.0",
            "You can't set a PO approval limit: you can't approve purchase orders yourself.",
        );

    // The group's other fields still save when the limit is left as it is.
    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(group_form("Buyers in Manila", &[VIEW, APPROVE], Some("10000.00")))
        .await
        .assert_redirect();
    assert_eq!(reload(&buyers).await?.name, "Buyers in Manila");

    Ok(())
}

#[laravel::test]
async fn a_group_cant_include_a_group_above_the_admins_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let seniors = custom_group(&s.alpha, "Seniors", &[VIEW, APPROVE], Some("200000")).await?;
    let juniors = custom_group(&s.alpha, "Juniors", &[VIEW, APPROVE], Some("20000")).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW], None).await?;

    let form = |implies: Vec<i64>| {
        json!({
            "name": "Buyers",
            "app": "purchase",
            "level": 9,
            "permissions": names(&[VIEW]),
            "implies": implies,
            "po_approval_limit": null,
        })
    };
    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(form(vec![seniors.id]))
        .await
        .assert_invalid(&["implies"])
        .assert_json_path("errors.implies.0", ABOVE_OWN);
    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(form(vec![juniors.id]))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn a_super_admin_sets_any_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], Some("10000")).await?;

    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], Some("999999999999")))
        .await
        .assert_redirect();
    assert_eq!(reload(&buyers).await?.po_approval_limit, Some(d("999999999999")));

    Ok(())
}

#[laravel::test]
async fn the_group_app_comes_from_the_app_list(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;

    for bad in ["general", "manufacturing"] {
        app.post("/alpha/settings/groups")
            .acting_as(&admin)
            .json(json!({ "name": "Odd", "app": bad }))
            .await
            .assert_invalid(&["app"]);
    }
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(json!({ "name": "Counters", "app": "inventory" }))
        .await
        .assert_redirect();
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(json!({ "name": "Auditors", "app": null }))
        .await
        .assert_redirect();
    let counters = Group::query()
        .filter(Group::company_id.eq(s.alpha.id) & Group::name.eq("Counters"))
        .first_or_fail()
        .await?;
    assert_eq!(counters.app.as_deref(), Some("inventory"));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Members
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn an_admin_cant_add_a_member_to_a_group_above_their_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let seniors = custom_group(&s.alpha, "Seniors", &[VIEW, APPROVE], Some("200000")).await?;
    let unlimited = custom_group(&s.alpha, "Heads", &[VIEW, APPROVE], None).await?;
    let peers = custom_group(&s.alpha, "Peers", &[VIEW, APPROVE], Some("50000")).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@limits.test", &[]).await?;

    // From the group page.
    for target in [&seniors, &unlimited] {
        app.post(format!("/alpha/settings/groups/{}/members", target.id))
            .acting_as(&admin)
            .json(json!({ "user_id": dana.id }))
            .await
            .assert_invalid(&["user_id"]);
    }
    app.post(format!("/alpha/settings/groups/{}/members", seniors.id))
        .acting_as(&admin)
        .json(json!({ "user_id": dana.id }))
        .await
        .assert_json_path("errors.user_id.0", ABOVE_OWN);

    // From the users list.
    app.post("/alpha/settings/group-assignments")
        .acting_as(&admin)
        .json(json!({ "user_ids": [dana.id], "group_id": seniors.id, "action": "add" }))
        .await
        .assert_invalid(&["group_id"]);

    // From the user's own page.
    app.put(format!("/alpha/settings/users/{}/groups", dana.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": [seniors.id] }))
        .await
        .assert_invalid(&["group_ids"]);
    // Through a group that includes it.
    let wrapper = custom_group(&s.alpha, "Wrapper", &[], None).await?;
    audit::transaction(async || access::set_group_implies(&wrapper, &[seniors.id]).await).await?;
    app.put(format!("/alpha/settings/users/{}/groups", dana.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": [wrapper.id] }))
        .await
        .assert_invalid(&["group_ids"]);

    // Permissions load once per test, so her groups are checked in the database here.
    assert!(
        !Group::query()
            .filter(Group::company_id.eq(s.alpha.id))
            .has_where(Group::users, User::id.eq(dana.id))
            .exists()
            .await?
    );

    // A group within their limit is fine, each way.
    app.post(format!("/alpha/settings/groups/{}/members", peers.id))
        .acting_as(&admin)
        .json(json!({ "user_id": dana.id }))
        .await
        .assert_redirect();
    assert_eq!(
        access::po_approval_limit(&dana, &s.alpha).await?,
        Some(access::ApprovalLimit::UpTo(d("50000")))
    );

    Ok(())
}

#[laravel::test]
async fn keeping_a_member_in_a_group_above_the_admins_limit_is_allowed(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let seniors = custom_group(&s.alpha, "Seniors", &[VIEW, APPROVE], Some("200000")).await?;
    let viewer = custom_group(&s.alpha, "PO viewers", &[VIEW], None).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@limits.test", &[]).await?;
    add_to(&seniors, &dana).await?;

    // Saving her groups with Seniors still in them only adds PO viewers.
    app.put(format!("/alpha/settings/users/{}/groups", dana.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": [seniors.id, viewer.id] }))
        .await
        .assert_redirect();
    // Removing her is always allowed.
    app.post("/alpha/settings/group-assignments")
        .acting_as(&admin)
        .json(json!({ "user_ids": [dana.id], "group_id": seniors.id, "action": "remove" }))
        .await
        .assert_redirect();
    assert_eq!(access::po_approval_limit(&dana, &s.alpha).await?, None);

    Ok(())
}

#[laravel::test]
async fn a_super_admin_adds_anyone_to_any_group(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let unlimited = custom_group(&s.alpha, "Heads", &[VIEW, APPROVE], None).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@limits.test", &[]).await?;

    app.post(format!("/alpha/settings/groups/{}/members", unlimited.id))
        .acting_as(&admin)
        .json(json!({ "user_id": dana.id }))
        .await
        .assert_redirect();
    assert_eq!(
        access::po_approval_limit(&dana, &s.alpha).await?,
        Some(access::ApprovalLimit::Unlimited)
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Overrides
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn an_override_cant_grant_approving(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@limits.test", &["purchase_user"]).await?;
    let url = format!("/alpha/settings/users/{}/overrides", dana.id);

    app.put(&url)
        .acting_as(&admin)
        .json(json!({ "granted": ["purchase-orders:approve"], "denied": [] }))
        .await
        .assert_invalid(&["granted"])
        .assert_json_path("errors.granted.0", FROM_A_GROUP);
    assert!(
        !PermissionOverride::query()
            .filter(PermissionOverride::user_id.eq(dana.id))
            .exists()
            .await?
    );

    // Approve-own and every other permission can still be granted; approving can be denied.
    app.put(&url)
        .acting_as(&admin)
        .json(json!({
            "granted": ["purchase-orders:approve-own"],
            "denied": ["purchase-orders:approve"],
        }))
        .await
        .assert_redirect();
    let manager = member_in(&s.alpha, "Max Manager", "max@limits.test", &["purchase_manager"]).await?;
    app.put(format!("/alpha/settings/users/{}/overrides", manager.id))
        .acting_as(&admin)
        .json(json!({ "granted": [], "denied": ["purchase-orders:approve"] }))
        .await
        .assert_redirect();
    assert_eq!(access::po_approval_limit(&manager, &s.alpha).await?, None);

    Ok(())
}

#[laravel::test]
async fn lifting_a_denial_counts_as_giving_the_groups_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let seniors = custom_group(&s.alpha, "Seniors", &[VIEW, APPROVE], Some("200000")).await?;
    let peers = custom_group(&s.alpha, "Peers", &[VIEW, APPROVE], Some("40000")).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@limits.test", &[]).await?;
    let max = member_in(&s.alpha, "Max Lee", "max@limits.test", &[]).await?;
    add_to(&seniors, &dana).await?;
    add_to(&peers, &max).await?;
    let super_admin = super_admin(&s.alpha).await?;
    for member in [&dana, &max] {
        app.put(format!("/alpha/settings/users/{}/overrides", member.id))
            .acting_as(&super_admin)
            .json(json!({ "granted": [], "denied": ["purchase-orders:approve"] }))
            .await
            .assert_redirect();
    }

    // Dana's groups give 200,000.00, above the admin's own.
    app.put(format!("/alpha/settings/users/{}/overrides", dana.id))
        .acting_as(&admin)
        .json(json!({ "granted": [], "denied": [] }))
        .await
        .assert_invalid(&["denied"])
        .assert_json_path("errors.denied.0", ABOVE_OWN);
    assert_eq!(access::po_approval_limit(&dana, &s.alpha).await?, None);
    // Other overrides still save while the denial stays.
    app.put(format!("/alpha/settings/users/{}/overrides", dana.id))
        .acting_as(&admin)
        .json(json!({ "granted": [], "denied": ["purchase-orders:approve", "suppliers:edit"] }))
        .await
        .assert_redirect();

    // Max's give 40,000.00, within it.
    app.put(format!("/alpha/settings/users/{}/overrides", max.id))
        .acting_as(&admin)
        .json(json!({ "granted": [], "denied": [] }))
        .await
        .assert_redirect();
    assert_eq!(
        access::po_approval_limit(&max, &s.alpha).await?,
        Some(access::ApprovalLimit::UpTo(d("40000")))
    );

    Ok(())
}

/// An override granting approve made before the rule (the migration removes them).
async fn old_approve_override(company: &Company, user: &User) -> laravel::Result<()> {
    audit::transaction(async || {
        create!(PermissionOverride {
            company_id: company.id,
            user_id: user.id,
            permission: "purchase-orders:approve",
            granted: true,
        })
        .await
        .map(|_| ())
    })
    .await
}

#[laravel::test]
async fn an_old_override_granting_approving_gives_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@limits.test", &["purchase_user"]).await?;
    old_approve_override(&s.alpha, &dana).await?;

    // Not in what React gets nor in what she may hand out, as the engine counts it.
    assert_eq!(access::po_approval_limit(&dana, &s.alpha).await?, None);
    assert!(
        !access::fresh_grants(s.alpha.id, dana.id)
            .await?
            .effective()
            .contains(&APPROVE)
    );
    let response = app.get("/alpha/dashboard").acting_as(&dana).await;
    response
        .assert_ok()
        .assert_inertia()
        .satisfies("auth.permissions", |names: Vec<String>| {
            names.contains(&"purchase-orders:view".to_owned()) && !names.contains(&"purchase-orders:approve".to_owned())
        });

    // Saving it again is refused like a new one; dropping it saves.
    let url = format!("/alpha/settings/users/{}/overrides", dana.id);
    app.put(&url)
        .acting_as(&admin)
        .json(json!({ "granted": ["purchase-orders:approve"], "denied": [] }))
        .await
        .assert_invalid(&["granted"]);
    app.put(&url)
        .acting_as(&admin)
        .json(json!({ "granted": [], "denied": [] }))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn an_admin_approving_only_by_an_old_override_gives_no_approving(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = member_in(&s.alpha, "Ada Admin", "ada@limits.test", &[access::ADMINISTRATOR]).await?;
    old_approve_override(&s.alpha, &admin).await?;
    let peers = custom_group(&s.alpha, "Peers", &[VIEW, APPROVE], Some("1000")).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW], None).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@limits.test", &[]).await?;

    app.post(format!("/alpha/settings/groups/{}/members", peers.id))
        .acting_as(&admin)
        .json(json!({ "user_id": dana.id }))
        .await
        .assert_invalid(&["user_id"]);
    app.post("/alpha/settings/group-assignments")
        .acting_as(&admin)
        .json(json!({ "user_ids": [dana.id], "group_id": peers.id, "action": "add" }))
        .await
        .assert_invalid(&["group_id"]);
    app.put(format!("/alpha/settings/users/{}/groups", dana.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": [peers.id] }))
        .await
        .assert_invalid(&["group_ids"]);
    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], Some("10")))
        .await
        .assert_invalid(&["permissions"]);
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(group_form("Seniors", &[VIEW, APPROVE], Some("10")))
        .await
        .assert_invalid(&["permissions"]);
    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(json!({
            "name": "Buyers",
            "app": "purchase",
            "level": 9,
            "permissions": names(&[VIEW]),
            "implies": [peers.id],
            "po_approval_limit": null,
        }))
        .await
        .assert_invalid(&["implies"]);
    assert_eq!(access::po_approval_limit(&dana, &s.alpha).await?, None);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Companies and permissions
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn betas_groups_are_untouched(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let alpha_users = group(&s.alpha, "purchase_user").await?;
    let beta_users = group(&s.beta, "purchase_user").await?;
    let permissions: Vec<String> = alpha_users.permissions().pluck(GroupPermission::permission).await?;

    app.put(format!("/alpha/settings/groups/{}", alpha_users.id))
        .acting_as(&admin)
        .json(json!({
            "name": alpha_users.name,
            "app": "purchase",
            "level": alpha_users.level,
            "permissions": permissions,
            "implies": [],
            "po_approval_limit": "50000",
        }))
        .await
        .assert_redirect();
    assert_eq!(reload(&alpha_users).await?.po_approval_limit, Some(d("50000")));
    assert_eq!(reload(&beta_users).await?.po_approval_limit, None);

    // Beta's group can't be reached through Alpha.
    app.put(format!("/alpha/settings/groups/{}", beta_users.id))
        .acting_as(&admin)
        .json(group_form("Taken over", &[VIEW, APPROVE], Some("1")))
        .await
        .assert_not_found();
    assert_eq!(reload(&beta_users).await?.po_approval_limit, None);

    // An Alpha admin with a limit in Alpha has none in Beta, so can't set one there.
    let admin = admin_with_limit(&s.alpha).await?;
    join(&s.beta, &admin).await?;
    crate::support::put_in_groups(&s.beta, &admin, &[access::ADMINISTRATOR]).await?;
    let buyers = custom_group(&s.beta, "Buyers", &[VIEW, APPROVE], Some("10000")).await?;
    app.put(format!("/beta/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(group_form("Buyers", &[VIEW, APPROVE], Some("20000")))
        .await
        .assert_invalid(&["po_approval_limit"]);

    Ok(())
}

#[laravel::test]
async fn setting_a_limit_needs_roles_manage(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], Some("10000")).await?;
    // Users and approving, but not groups.
    let manager = member_in(&s.alpha, "Max Manager", "max@limits.test", &["purchase_manager"]).await?;
    let users_manager = custom_group(&s.alpha, "User managers", &[Permission::UsersManage], None).await?;
    add_to(&users_manager, &manager).await?;

    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&manager)
        .json(group_form("Buyers", &[VIEW, APPROVE], Some("5000")))
        .await
        .assert_forbidden();
    assert_eq!(reload(&buyers).await?.po_approval_limit, Some(d("10000")));

    Ok(())
}
