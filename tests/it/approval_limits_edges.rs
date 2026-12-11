//! Edge cases for purchase order approval limits on groups (Sprint 14 slice 4): every path that
//! hands out a limit, implied chains, two-step tricks, odd input, history and the old overrides.

use crate::support::{entries, join, member_in, put_in_groups, two_companies};
use app::access::{self, ApprovalLimit, Permission};
use app::audit;
use app::models::{AuditLog, Company, Group, GroupPermission, PermissionOverride, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

#[path = "../../database/migrations/2026_12_17_000000_remove_po_approve_overrides.rs"]
mod remove_po_approve_overrides;

const APPROVE: Permission = Permission::PurchaseOrdersApprove;
const VIEW: Permission = Permission::PurchaseOrdersView;
const ABOVE_OWN: &str = "You can't give a PO approval limit above your own: 50,000.00.";

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

fn up_to(text: &str) -> Option<ApprovalLimit> {
    Some(ApprovalLimit::UpTo(d(text)))
}

/// A custom Purchase group with these permissions, limit and included groups.
async fn custom_group(
    company: &Company,
    name: &str,
    permissions: &[Permission],
    limit: Option<&str>,
    implies: &[i64],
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
        access::set_group_implies(&group, implies).await?;
        Ok(group)
    })
    .await
}

async fn add_to(group: &Group, user: &User) -> laravel::Result<()> {
    audit::transaction(async || access::add_to_group(group, user).await.map(|_| ())).await
}

async fn deny_override(company: &Company, user: &User, permission: Permission, granted: bool) -> laravel::Result<()> {
    audit::transaction(async || {
        create!(PermissionOverride {
            company_id: company.id,
            user_id: user.id,
            permission: permission.name(),
            granted: granted,
        })
        .await
        .map(|_| ())
    })
    .await
}

/// An Administrator of `company` who may approve purchase orders up to `limit`.
async fn admin_with(company: &Company, email: &str, limit: Option<&str>) -> laravel::Result<User> {
    let admin = member_in(company, "Ada Admin", email, &[access::ADMINISTRATOR]).await?;
    let approvers = custom_group(company, &format!("Approvers {email}"), &[VIEW, APPROVE], limit, &[]).await?;
    add_to(&approvers, &admin).await?;
    Ok(admin)
}

async fn admin_with_limit(company: &Company) -> laravel::Result<User> {
    admin_with(company, "ada@edges.test", Some("50000")).await
}

/// A super admin, with Alpha given an ordinary Administrator (a company without one refuses
/// every access change).
async fn super_admin(alpha: &Company) -> laravel::Result<User> {
    member_in(alpha, "Olga Owner", "olga@edges.test", &[access::ADMINISTRATOR]).await?;
    create!(User::factory() { name: "Sam Super", email: "sam@edges.test", is_super_admin: true }).await
}

fn names(permissions: &[Permission]) -> Vec<&'static str> {
    permissions.iter().map(|p| p.name()).collect()
}

fn form(name: &str, permissions: &[Permission], limit: Value, implies: &[i64]) -> Value {
    json!({
        "name": name,
        "app": "purchase",
        "level": 9,
        "permissions": names(permissions),
        "implies": implies,
        "po_approval_limit": limit,
    })
}

async fn reload(group: &Group) -> laravel::Result<Group> {
    Group::find_or_fail(group.id).await
}

async fn own_permissions(group: &Group) -> laravel::Result<Vec<String>> {
    group.permissions().pluck(GroupPermission::permission).await
}

async fn implied_ids(group: &Group) -> laravel::Result<Vec<i64>> {
    Ok(group.implies().get().await?.iter().map(|g| g.id).collect())
}

async fn is_in(group: &Group, user: &User) -> laravel::Result<bool> {
    Group::query()
        .filter(Group::id.eq(group.id))
        .has_where(Group::users, User::id.eq(user.id))
        .exists()
        .await
}

/// The group's "PO approval limit" changes, oldest first, as `[old, new]`.
async fn limit_changes(group: &Group) -> laravel::Result<Vec<Value>> {
    Ok(entries("group", group.id)
        .await?
        .iter()
        .flat_map(|log| log.changes.0.iter())
        .filter(|change| change.field == "PO approval limit")
        .map(|change| json!([change.old, change.new]))
        .collect())
}

/// Every way to put `member` in `target`, each expected to be refused with `refusal`.
async fn every_path_refused(app: &Application, admin: &User, target: &Group, member: &User, refusal: &str) {
    app.post(format!("/alpha/settings/groups/{}/members", target.id))
        .acting_as(admin)
        .json(json!({ "user_id": member.id }))
        .await
        .assert_invalid(&["user_id"])
        .assert_json_path("errors.user_id.0", refusal);
    app.post("/alpha/settings/group-assignments")
        .acting_as(admin)
        .json(json!({ "user_ids": [member.id], "group_id": target.id, "action": "add" }))
        .await
        .assert_invalid(&["group_id"])
        .assert_json_path("errors.group_id.0", refusal);
    app.put(format!("/alpha/settings/users/{}/groups", member.id))
        .acting_as(admin)
        .json(json!({ "group_ids": [target.id] }))
        .await
        .assert_invalid(&["group_ids"])
        .assert_json_path("errors.group_ids.0", refusal);
}

// ---------------------------------------------------------------------------------------------
// Implied groups
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_chain_of_includes_carries_the_limit_through_every_path(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    // A includes B includes C, and only C approves.
    let c = custom_group(&s.alpha, "C seniors", &[VIEW, APPROVE], Some("200000"), &[]).await?;
    let b = custom_group(&s.alpha, "B middle", &[VIEW], None, &[c.id]).await?;
    let a = custom_group(&s.alpha, "A top", &[], None, &[b.id]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &[]).await?;

    assert_eq!(
        access::po_approval_limit_given_by(s.alpha.id, &[a.id]).await?,
        up_to("200000")
    );
    every_path_refused(&app, &admin, &a, &dana, ABOVE_OWN).await;
    assert!(!is_in(&a, &dana).await?);

    // Making another group include A is refused too, on create and on update.
    let x = custom_group(&s.alpha, "X other", &[VIEW], None, &[]).await?;
    app.put(format!("/alpha/settings/groups/{}", x.id))
        .acting_as(&admin)
        .json(form("X other", &[VIEW], Value::Null, &[a.id]))
        .await
        .assert_invalid(&["implies"])
        .assert_json_path("errors.implies.0", ABOVE_OWN);
    assert!(implied_ids(&x).await?.is_empty());
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(form("Y new", &[VIEW], Value::Null, &[a.id]))
        .await
        .assert_invalid(&["implies"]);
    assert!(!Group::query().filter(Group::name.eq("Y new")).exists().await?);

    // A member put in A by a super admin gets C's limit.
    let olga = super_admin(&s.alpha).await?;
    let eli = member_in(&s.alpha, "Eli Tan", "eli@edges.test", &[]).await?;
    app.post(format!("/alpha/settings/groups/{}/members", a.id))
        .acting_as(&olga)
        .json(json!({ "user_id": eli.id }))
        .await
        .assert_redirect();
    assert_eq!(access::po_approval_limit(&eli, &s.alpha).await?, up_to("200000"));

    Ok(())
}

#[laravel::test]
async fn includes_in_a_loop_are_checked_without_hanging(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let a = custom_group(&s.alpha, "Loop A", &[VIEW], None, &[]).await?;
    let b = custom_group(&s.alpha, "Loop B", &[VIEW, APPROVE], Some("75000"), &[a.id]).await?;
    audit::transaction(async || access::set_group_implies(&a, &[b.id]).await).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &[]).await?;

    every_path_refused(&app, &admin, &a, &dana, ABOVE_OWN).await;

    Ok(())
}

#[laravel::test]
async fn a_group_approving_only_through_an_include_checks_the_included_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let seniors = custom_group(&s.alpha, "Seniors", &[VIEW, APPROVE], Some("200000"), &[]).await?;
    let wrapper = custom_group(&s.alpha, "Wrapper", &[VIEW], None, &[seniors.id]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &[]).await?;

    // The wrapper's own limit counts for nothing while it doesn't approve itself, so editing it
    // (and keeping the include it already has) is fine.
    app.put(format!("/alpha/settings/groups/{}", wrapper.id))
        .acting_as(&admin)
        .json(form("Wrapper renamed", &[VIEW], json!("1000000"), &[seniors.id]))
        .await
        .assert_redirect();
    assert_eq!(reload(&wrapper).await?.name, "Wrapper renamed");
    // Its members still can't be added: they would get the 200,000.00.
    every_path_refused(&app, &admin, &wrapper, &dana, ABOVE_OWN).await;

    // Starting to approve itself with that 1,000,000.00 is refused.
    app.put(format!("/alpha/settings/groups/{}", wrapper.id))
        .acting_as(&admin)
        .json(form(
            "Wrapper renamed",
            &[VIEW, APPROVE],
            json!("1000000"),
            &[seniors.id],
        ))
        .await
        .assert_invalid(&["po_approval_limit"]);
    assert_eq!(own_permissions(&wrapper).await?, ["purchase-orders:view"]);

    Ok(())
}

#[laravel::test]
async fn a_limit_on_a_group_without_approve_adds_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let big = custom_group(&s.alpha, "Big", &[VIEW], Some("9000000"), &[]).await?;
    let small = custom_group(&s.alpha, "Small", &[VIEW, APPROVE], Some("1000"), &[big.id]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &[]).await?;
    add_to(&small, &dana).await?;
    assert_eq!(access::po_approval_limit(&dana, &s.alpha).await?, up_to("1000"));
    assert_eq!(
        access::po_approval_limit_given_by(s.alpha.id, &[small.id]).await?,
        up_to("1000")
    );

    // An included group approving with no limit beats the including group's limit.
    let unlimited = custom_group(&s.alpha, "Heads", &[VIEW, APPROVE], None, &[]).await?;
    let capped = custom_group(&s.alpha, "Capped", &[VIEW, APPROVE], Some("10"), &[unlimited.id]).await?;
    let eli = member_in(&s.alpha, "Eli Tan", "eli@edges.test", &[]).await?;
    add_to(&capped, &eli).await?;
    assert_eq!(
        access::po_approval_limit(&eli, &s.alpha).await?,
        Some(ApprovalLimit::Unlimited)
    );

    let _ = app;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Adding yourself, equal limits, lowering, the editor's own denial
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn an_admin_cant_add_themselves_above_their_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let seniors = custom_group(&s.alpha, "Seniors", &[VIEW, APPROVE], Some("200000"), &[]).await?;

    app.post(format!("/alpha/settings/groups/{}/members", seniors.id))
        .acting_as(&admin)
        .json(json!({ "user_id": admin.id }))
        .await
        .assert_invalid(&["user_id"]);
    // From their own user page, keeping their current groups.
    let mut mine: Vec<i64> = Group::query()
        .filter(Group::company_id.eq(s.alpha.id))
        .has_where(Group::users, User::id.eq(admin.id))
        .pluck(Group::id)
        .await?;
    mine.push(seniors.id);
    app.put(format!("/alpha/settings/users/{}/groups", admin.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": mine }))
        .await
        .assert_invalid(&["group_ids"]);
    assert!(!is_in(&seniors, &admin).await?);

    Ok(())
}

#[laravel::test]
async fn a_limit_equal_to_the_admins_own_is_allowed_on_every_path(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let peers = custom_group(&s.alpha, "Peers", &[VIEW, APPROVE], Some("50000.00"), &[]).await?;
    let wrapper = custom_group(&s.alpha, "Wrapper", &[VIEW], None, &[]).await?;
    let [m1, m2, m3, m4] = [
        member_in(&s.alpha, "Ann One", "m1@edges.test", &[]).await?,
        member_in(&s.alpha, "Bob Two", "m2@edges.test", &[]).await?,
        member_in(&s.alpha, "Cy Three", "m3@edges.test", &[]).await?,
        member_in(&s.alpha, "Di Four", "m4@edges.test", &[]).await?,
    ];

    app.post(format!("/alpha/settings/groups/{}/members", peers.id))
        .acting_as(&admin)
        .json(json!({ "user_id": m1.id }))
        .await
        .assert_redirect();
    app.post("/alpha/settings/group-assignments")
        .acting_as(&admin)
        .json(json!({ "user_ids": [m2.id], "group_id": peers.id, "action": "add" }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/settings/users/{}/groups", m3.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": [peers.id] }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/settings/groups/{}", wrapper.id))
        .acting_as(&admin)
        .json(form("Wrapper", &[VIEW], Value::Null, &[peers.id]))
        .await
        .assert_redirect();
    // Lifting a denial on a member whose groups give exactly 50,000.00.
    add_to(&peers, &m4).await?;
    deny_override(&s.alpha, &m4, APPROVE, false).await?;
    app.put(format!("/alpha/settings/users/{}/overrides", m4.id))
        .acting_as(&admin)
        .json(json!({ "granted": [], "denied": [] }))
        .await
        .assert_redirect();

    for member in [&m1, &m2, &m3, &m4] {
        assert_eq!(access::po_approval_limit(member, &s.alpha).await?, up_to("50000"));
    }
    assert_eq!(implied_ids(&wrapper).await?, [peers.id]);

    Ok(())
}

#[laravel::test]
async fn lowering_an_unlimited_group_must_land_within_the_admins_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let heads = custom_group(&s.alpha, "Heads", &[VIEW, APPROVE], None, &[]).await?;
    let url = format!("/alpha/settings/groups/{}", heads.id);

    app.put(&url)
        .acting_as(&admin)
        .json(form("Heads", &[VIEW, APPROVE], json!("60000"), &[]))
        .await
        .assert_invalid(&["po_approval_limit"])
        .assert_json_path("errors.po_approval_limit.0", ABOVE_OWN);
    assert_eq!(reload(&heads).await?.po_approval_limit, None);
    app.put(&url)
        .acting_as(&admin)
        .json(form("Heads", &[VIEW, APPROVE], json!("50000"), &[]))
        .await
        .assert_redirect();
    assert_eq!(reload(&heads).await?.po_approval_limit, Some(d("50000")));

    // Removing approve from it needs no limit at all.
    app.put(&url)
        .acting_as(&admin)
        .json(form("Heads", &[VIEW], Value::Null, &[]))
        .await
        .assert_redirect();
    assert_eq!(own_permissions(&heads).await?, ["purchase-orders:view"]);

    Ok(())
}

#[laravel::test]
async fn an_admin_whose_approving_is_denied_gives_no_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with(&s.alpha, "denied@edges.test", Some("200000")).await?;
    deny_override(&s.alpha, &admin, APPROVE, false).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], Some("10000"), &[]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &[]).await?;

    assert_eq!(access::po_approval_limit(&admin, &s.alpha).await?, None);
    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(form("Buyers", &[VIEW, APPROVE], json!("5000"), &[]))
        .await
        .assert_invalid(&["po_approval_limit"])
        .assert_json_path(
            "errors.po_approval_limit.0",
            "You can't set a PO approval limit: you can't approve purchase orders yourself.",
        );
    // Approve isn't theirs to give at all, so members are refused by the access check first.
    app.post(format!("/alpha/settings/groups/{}/members", buyers.id))
        .acting_as(&admin)
        .json(json!({ "user_id": dana.id }))
        .await
        .assert_invalid(&["user_id"]);
    assert!(!is_in(&buyers, &dana).await?);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Two-step tricks and combined saves
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn removing_approve_then_adding_it_back_with_a_higher_limit_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], Some("10000"), &[]).await?;
    let url = format!("/alpha/settings/groups/{}", buyers.id);

    // Step 1: drop approve and park a big limit on it, which counts for nothing yet.
    app.put(&url)
        .acting_as(&admin)
        .json(form("Buyers", &[VIEW], json!("1000000"), &[]))
        .await
        .assert_redirect();
    // Step 2: approve again, the parked limit unchanged.
    app.put(&url)
        .acting_as(&admin)
        .json(form("Buyers", &[VIEW, APPROVE], json!("1000000"), &[]))
        .await
        .assert_invalid(&["po_approval_limit"])
        .assert_json_path("errors.po_approval_limit.0", ABOVE_OWN);
    // Or with no limit.
    app.put(&url)
        .acting_as(&admin)
        .json(form("Buyers", &[VIEW, APPROVE], Value::Null, &[]))
        .await
        .assert_invalid(&["po_approval_limit"]);
    assert_eq!(own_permissions(&buyers).await?, ["purchase-orders:view"]);
    assert_eq!(
        access::po_approval_limit_given_by(s.alpha.id, &[buyers.id]).await?,
        None
    );

    Ok(())
}

#[laravel::test]
async fn a_limit_and_includes_changed_in_one_save_are_both_checked(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let seniors = custom_group(&s.alpha, "Seniors", &[VIEW, APPROVE], Some("200000"), &[]).await?;
    let juniors = custom_group(&s.alpha, "Juniors", &[VIEW, APPROVE], Some("20000"), &[]).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], Some("10000"), &[]).await?;
    let url = format!("/alpha/settings/groups/{}", buyers.id);

    // A fine limit with an include above the admin's.
    app.put(&url)
        .acting_as(&admin)
        .json(form("Buyers", &[VIEW, APPROVE], json!("40000"), &[seniors.id]))
        .await
        .assert_invalid(&["implies"]);
    // A limit above the admin's with a fine include.
    app.put(&url)
        .acting_as(&admin)
        .json(form("Buyers", &[VIEW, APPROVE], json!("60000"), &[juniors.id]))
        .await
        .assert_invalid(&["po_approval_limit"]);
    let unchanged = reload(&buyers).await?;
    assert_eq!(unchanged.po_approval_limit, Some(d("10000")));
    assert!(implied_ids(&buyers).await?.is_empty());

    // Both within it: saved together.
    app.put(&url)
        .acting_as(&admin)
        .json(form("Buyers", &[VIEW, APPROVE], json!("40000"), &[juniors.id]))
        .await
        .assert_redirect();
    assert_eq!(reload(&buyers).await?.po_approval_limit, Some(d("40000")));
    assert_eq!(implied_ids(&buyers).await?, [juniors.id]);

    Ok(())
}

#[laravel::test]
async fn the_limit_is_compared_by_value_not_by_its_text(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let seniors = custom_group(&s.alpha, "Seniors", &[VIEW, APPROVE], Some("200000.00"), &[]).await?;
    let url = format!("/alpha/settings/groups/{}", seniors.id);
    let created = limit_changes(&seniors).await?;

    // The same limit written differently is no change, so a rename above the admin's limit stays allowed.
    for (name, same) in [
        ("Seniors A", json!("200000")),
        ("Seniors B", json!("200000.0")),
        ("Seniors C", json!(200000)),
    ] {
        app.put(&url)
            .acting_as(&admin)
            .json(form(name, &[VIEW, APPROVE], same, &[]))
            .await
            .assert_redirect();
        assert_eq!(reload(&seniors).await?.name, name);
    }
    // And it writes no limit line in History.
    assert_eq!(limit_changes(&seniors).await?, created);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn odd_limits_are_refused_never_a_server_error(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], Some("10000"), &[]).await?;
    let url = format!("/alpha/settings/groups/{}", buyers.id);
    let created = limit_changes(&buyers).await?;

    for bad in [
        json!("50000.005"),
        json!(50000.005),
        json!("-0.01"),
        json!(-5),
        json!("1e20"),
        json!("99999999999999999999999999999999"),
        json!("1000000000000"),
        json!("999999999999.991"),
        json!("1,000"),
        json!("NaN"),
        json!("abc"),
        json!(true),
        json!([1]),
        json!({ "amount": 1 }),
    ] {
        let response = app
            .put(&url)
            .acting_as(&admin)
            .json(form("Buyers", &[VIEW, APPROVE], bad.clone(), &[]))
            .await;
        assert_eq!(response.status().as_u16(), 422, "{bad} gave {}", response.status());
    }
    assert_eq!(reload(&buyers).await?.po_approval_limit, Some(d("10000")));
    assert_eq!(limit_changes(&buyers).await?, created);

    Ok(())
}

#[laravel::test]
async fn good_limits_are_kept_to_the_centavo(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], None, &[]).await?;
    let url = format!("/alpha/settings/groups/{}", buyers.id);

    for (sent, kept) in [
        (json!("50000.5"), "50000.50"),
        (json!(1234.25), "1234.25"),
        (json!("0"), "0.00"),
        (json!("999999999999"), "999999999999.00"),
        (json!("999999999999.99"), "999999999999.99"),
    ] {
        app.put(&url)
            .acting_as(&admin)
            .json(form("Buyers", &[VIEW, APPROVE], sent.clone(), &[]))
            .await
            .assert_redirect();
        assert_eq!(reload(&buyers).await?.po_approval_limit, Some(d(kept)), "{sent}");
        let response = app.get(&url).acting_as(&admin).await;
        response.assert_ok().assert_inertia().equals("poApprovalLimit", kept);
    }

    Ok(())
}

/// The group form keeps an empty limit as `''` and sends it as it is (`Form.tsx`
/// `po_approval_limit: poApprovalLimit ?? ''`), so the server must read `''` as no limit.
#[laravel::test]
async fn an_empty_limit_from_the_form_is_no_limit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], Some("10000"), &[]).await?;

    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(form("Buyers", &[VIEW, APPROVE], json!(""), &[]))
        .await
        .assert_redirect();
    assert_eq!(reload(&buyers).await?.po_approval_limit, None);

    // A new group saved without touching the field.
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(form("Viewers", &[VIEW], json!(""), &[]))
        .await
        .assert_redirect();
    assert!(Group::query().filter(Group::name.eq("Viewers")).exists().await?);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn each_limit_change_writes_one_line_and_a_no_op_none(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], None, &[]).await?;
    let url = format!("/alpha/settings/groups/{}", buyers.id);
    let before = entries("group", buyers.id).await?.len();

    for limit in [
        json!("50000"),
        json!("75000.5"),
        json!("75000.50"),
        Value::Null,
        Value::Null,
    ] {
        app.put(&url)
            .acting_as(&admin)
            .json(form("Buyers", &[VIEW, APPROVE], limit, &[]))
            .await
            .assert_redirect();
    }
    assert_eq!(
        limit_changes(&buyers).await?,
        [
            json!(["No limit", "50,000.00"]),
            json!(["50,000.00", "75,000.50"]),
            json!(["75,000.50", "No limit"]),
        ]
    );
    assert_eq!(entries("group", buyers.id).await?.len(), before + 3);

    // The group page's History shows the line.
    let history = crate::support::page_history(&app, &admin, url).await;
    let text = serde_json::to_string(&history).expect("json");
    assert!(text.contains("PO approval limit"), "{text}");

    Ok(())
}

#[laravel::test]
async fn refused_saves_write_no_history(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_with_limit(&s.alpha).await?;
    let seniors = custom_group(&s.alpha, "Seniors", &[VIEW, APPROVE], Some("200000"), &[]).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW], None, &[]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &[]).await?;
    let max = member_in(&s.alpha, "Max Lee", "max@edges.test", &[]).await?;
    add_to(&seniors, &max).await?;
    deny_override(&s.alpha, &max, APPROVE, false).await?;
    let count = || async { AuditLog::query().count().await.expect("entries") };
    let before = count().await;

    app.put(format!("/alpha/settings/groups/{}", seniors.id))
        .acting_as(&admin)
        .json(form("Seniors renamed", &[VIEW, APPROVE], json!("300000"), &[]))
        .await
        .assert_invalid(&["po_approval_limit"]);
    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(form("Buyers renamed", &[VIEW], Value::Null, &[seniors.id]))
        .await
        .assert_invalid(&["implies"]);
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(form("Brand new", &[VIEW, APPROVE], Value::Null, &[]))
        .await
        .assert_invalid(&["po_approval_limit"]);
    every_path_refused(&app, &admin, &seniors, &dana, ABOVE_OWN).await;
    app.put(format!("/alpha/settings/users/{}/overrides", max.id))
        .acting_as(&admin)
        .json(json!({ "granted": ["purchase-orders:view"], "denied": [] }))
        .await
        .assert_invalid(&["denied"]);
    app.put(format!("/alpha/settings/users/{}/overrides", dana.id))
        .acting_as(&admin)
        .json(json!({ "granted": ["purchase-orders:approve"], "denied": [] }))
        .await
        .assert_invalid(&["granted"]);

    assert_eq!(count().await, before);
    assert_eq!(reload(&seniors).await?.name, "Seniors");
    assert_eq!(reload(&buyers).await?.name, "Buyers");

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// What React gets
// ---------------------------------------------------------------------------------------------

async fn shared_permissions(app: &Application, user: &User) -> Vec<String> {
    let response = app.get("/alpha/dashboard").acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    serde_json::from_value(page.prop("auth.permissions").cloned().expect("auth.permissions")).expect("names")
}

#[laravel::test]
async fn react_gets_approve_only_when_a_group_gives_it(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let approvers = custom_group(&s.alpha, "Approvers", &[VIEW, APPROVE], Some("50000"), &[]).await?;
    let limit_only = custom_group(&s.alpha, "Limit only", &[VIEW], Some("50000"), &[]).await?;
    let approve = APPROVE.name().to_owned();

    let in_group = member_in(&s.alpha, "Ann One", "m1@edges.test", &[]).await?;
    add_to(&approvers, &in_group).await?;
    assert!(shared_permissions(&app, &in_group).await.contains(&approve));

    let denied = member_in(&s.alpha, "Bob Two", "m2@edges.test", &[]).await?;
    add_to(&approvers, &denied).await?;
    deny_override(&s.alpha, &denied, APPROVE, false).await?;
    let names = shared_permissions(&app, &denied).await;
    assert!(names.contains(&VIEW.name().to_owned()) && !names.contains(&approve));

    let with_limit_only = member_in(&s.alpha, "Cy Three", "m3@edges.test", &[]).await?;
    add_to(&limit_only, &with_limit_only).await?;
    assert!(!shared_permissions(&app, &with_limit_only).await.contains(&approve));

    // An old grant override on top of a limited group changes nothing: the group's limit holds.
    let both = member_in(&s.alpha, "Di Four", "m4@edges.test", &[]).await?;
    add_to(&approvers, &both).await?;
    deny_override(&s.alpha, &both, APPROVE, true).await?;
    assert!(shared_permissions(&app, &both).await.contains(&approve));
    assert_eq!(access::po_approval_limit(&both, &s.alpha).await?, up_to("50000"));

    let sam = super_admin(&s.alpha).await?;
    assert!(shared_permissions(&app, &sam).await.contains(&approve));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The migration removing old grant overrides
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_migration_removes_only_grants_of_approving(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let granted = member_in(&s.alpha, "Ann One", "m1@edges.test", &[]).await?;
    let denied = member_in(&s.alpha, "Bob Two", "m2@edges.test", &[]).await?;
    deny_override(&s.alpha, &granted, APPROVE, true).await?;
    deny_override(&s.alpha, &granted, Permission::PurchaseOrdersApproveOwn, true).await?;
    deny_override(&s.alpha, &denied, APPROVE, false).await?;
    join(&s.beta, &granted).await?;
    deny_override(&s.beta, &granted, APPROVE, true).await?;
    let history_before = AuditLog::query().count().await?;

    let mut tx = laravel::db::begin().await?;
    remove_po_approve_overrides::migrate(&mut tx).await?;
    tx.commit().await?;

    let left: Vec<(i64, i64, String, bool)> = PermissionOverride::query()
        .order_by(PermissionOverride::id)
        .get()
        .await?
        .into_iter()
        .map(|o| (o.company_id, o.user_id, o.permission, o.granted))
        .collect();
    assert_eq!(
        left,
        [
            (s.alpha.id, granted.id, "purchase-orders:approve-own".to_owned(), true),
            (s.alpha.id, denied.id, "purchase-orders:approve".to_owned(), false),
        ]
    );
    assert_eq!(AuditLog::query().count().await?, history_before);

    // Running it again changes nothing.
    let mut tx = laravel::db::begin().await?;
    remove_po_approve_overrides::migrate(&mut tx).await?;
    tx.commit().await?;
    assert_eq!(PermissionOverride::query().count().await?, 2);

    let _ = app;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Super admins, companies, permissions
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_super_admin_hands_out_any_limit_on_every_path(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let sam = super_admin(&s.alpha).await?;
    let heads = custom_group(&s.alpha, "Heads", &[VIEW, APPROVE], None, &[]).await?;
    let wrapper = custom_group(&s.alpha, "Wrapper", &[VIEW], None, &[]).await?;
    let [m1, m2, m3, m4] = [
        member_in(&s.alpha, "Ann One", "m1@edges.test", &[]).await?,
        member_in(&s.alpha, "Bob Two", "m2@edges.test", &[]).await?,
        member_in(&s.alpha, "Cy Three", "m3@edges.test", &[]).await?,
        member_in(&s.alpha, "Di Four", "m4@edges.test", &[]).await?,
    ];

    app.post("/alpha/settings/groups")
        .acting_as(&sam)
        .json(form("Unlimited new", &[VIEW, APPROVE], Value::Null, &[heads.id]))
        .await
        .assert_redirect();
    app.post(format!("/alpha/settings/groups/{}/members", heads.id))
        .acting_as(&sam)
        .json(json!({ "user_id": m1.id }))
        .await
        .assert_redirect();
    app.post("/alpha/settings/group-assignments")
        .acting_as(&sam)
        .json(json!({ "user_ids": [m2.id], "group_id": heads.id, "action": "add" }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/settings/users/{}/groups", m3.id))
        .acting_as(&sam)
        .json(json!({ "group_ids": [heads.id] }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/settings/groups/{}", wrapper.id))
        .acting_as(&sam)
        .json(form("Wrapper", &[VIEW], Value::Null, &[heads.id]))
        .await
        .assert_redirect();
    add_to(&heads, &m4).await?;
    deny_override(&s.alpha, &m4, APPROVE, false).await?;
    app.put(format!("/alpha/settings/users/{}/overrides", m4.id))
        .acting_as(&sam)
        .json(json!({ "granted": [], "denied": [] }))
        .await
        .assert_redirect();

    for member in [&m1, &m2, &m3, &m4] {
        assert_eq!(
            access::po_approval_limit(member, &s.alpha).await?,
            Some(ApprovalLimit::Unlimited)
        );
    }
    // Even a super admin can't grant approving by override.
    app.put(format!("/alpha/settings/users/{}/overrides", m4.id))
        .acting_as(&sam)
        .json(json!({ "granted": ["purchase-orders:approve"], "denied": [] }))
        .await
        .assert_invalid(&["granted"]);

    Ok(())
}

#[laravel::test]
async fn limits_count_per_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // 50,000.00 in Alpha, no limit in Beta.
    let admin = admin_with_limit(&s.alpha).await?;
    join(&s.beta, &admin).await?;
    put_in_groups(&s.beta, &admin, &[access::ADMINISTRATOR, "purchase_manager"]).await?;
    member_in(&s.beta, "Bea Boss", "bea-boss@edges.test", &[access::ADMINISTRATOR]).await?;
    let alpha_seniors = custom_group(&s.alpha, "Seniors", &[VIEW, APPROVE], Some("200000"), &[]).await?;
    let beta_seniors = custom_group(&s.beta, "Seniors", &[VIEW, APPROVE], Some("200000"), &[]).await?;

    app.put(format!("/beta/settings/groups/{}", beta_seniors.id))
        .acting_as(&admin)
        .json(form("Seniors", &[VIEW, APPROVE], json!("900000"), &[]))
        .await
        .assert_redirect();
    app.put(format!("/alpha/settings/groups/{}", alpha_seniors.id))
        .acting_as(&admin)
        .json(form("Seniors", &[VIEW, APPROVE], json!("900000"), &[]))
        .await
        .assert_invalid(&["po_approval_limit"]);
    assert_eq!(reload(&alpha_seniors).await?.po_approval_limit, Some(d("200000")));
    assert_eq!(reload(&beta_seniors).await?.po_approval_limit, Some(d("900000")));

    // Beta's groups can't be named from Alpha's forms.
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &[]).await?;
    app.put(format!("/alpha/settings/users/{}/groups", dana.id))
        .acting_as(&admin)
        .json(json!({ "group_ids": [beta_seniors.id] }))
        .await
        .assert_invalid(&["group_ids.0"]);
    app.post("/alpha/settings/group-assignments")
        .acting_as(&admin)
        .json(json!({ "user_ids": [dana.id], "group_id": beta_seniors.id, "action": "add" }))
        .await
        .assert_invalid(&["group_id"]);
    let wrapper = custom_group(&s.alpha, "Wrapper", &[VIEW], None, &[]).await?;
    app.put(format!("/alpha/settings/groups/{}", wrapper.id))
        .acting_as(&admin)
        .json(form("Wrapper", &[VIEW], Value::Null, &[beta_seniors.id]))
        .await
        .assert_invalid(&["implies.0"]);
    app.post(format!("/alpha/settings/groups/{}/members", beta_seniors.id))
        .acting_as(&admin)
        .json(json!({ "user_id": dana.id }))
        .await
        .assert_not_found();
    assert!(!is_in(&beta_seniors, &dana).await?);
    assert!(implied_ids(&wrapper).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn each_path_needs_its_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW, APPROVE], Some("10000"), &[]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &[]).await?;
    // Approve with no limit, but neither users:manage nor roles:manage.
    let one = member_in(&s.alpha, "Ann One", "m1@edges.test", &["purchase_manager"]).await?;
    let two = member_in(&s.alpha, "Bob Two", "m2@edges.test", &["purchase_manager"]).await?;
    let three = member_in(&s.alpha, "Cy Three", "m3@edges.test", &["purchase_manager"]).await?;
    let four = member_in(&s.alpha, "Di Four", "m4@edges.test", &["purchase_manager"]).await?;
    let five = member_in(&s.alpha, "Ed Five", "m5@edges.test", &["purchase_manager"]).await?;
    deny_override(&s.alpha, &dana, APPROVE, false).await?;

    app.post("/alpha/settings/groups")
        .acting_as(&one)
        .json(form("New", &[VIEW, APPROVE], json!("1"), &[]))
        .await
        .assert_forbidden();
    app.post(format!("/alpha/settings/groups/{}/members", buyers.id))
        .acting_as(&two)
        .json(json!({ "user_id": dana.id }))
        .await
        .assert_forbidden();
    app.post("/alpha/settings/group-assignments")
        .acting_as(&three)
        .json(json!({ "user_ids": [dana.id], "group_id": buyers.id, "action": "add" }))
        .await
        .assert_forbidden();
    app.put(format!("/alpha/settings/users/{}/groups", dana.id))
        .acting_as(&four)
        .json(json!({ "group_ids": [buyers.id] }))
        .await
        .assert_forbidden();
    app.put(format!("/alpha/settings/users/{}/overrides", dana.id))
        .acting_as(&five)
        .json(json!({ "granted": [], "denied": [] }))
        .await
        .assert_forbidden();

    assert!(!Group::query().filter(Group::name.eq("New")).exists().await?);
    assert!(!is_in(&buyers, &dana).await?);
    assert!(
        PermissionOverride::query()
            .filter(PermissionOverride::user_id.eq(dana.id))
            .exists()
            .await?
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The editor's own right, re-checked under the lock (a right taken away while a save waits for
// the lock: `access_locks`)
// ---------------------------------------------------------------------------------------------

/// A super admin needs no group or override for it.
#[laravel::test]
async fn a_super_admin_passes_the_check_under_the_lock(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = super_admin(&s.alpha).await?;
    join(&s.alpha, &admin).await?;
    let buyers = custom_group(&s.alpha, "Buyers", &[VIEW], None, &[]).await?;
    deny_override(&s.alpha, &admin, Permission::RolesManage, false).await?;

    app.put(format!("/alpha/settings/groups/{}", buyers.id))
        .acting_as(&admin)
        .json(form("Renamed", &[VIEW], Value::Null, &[]))
        .await
        .assert_redirect();
    assert_eq!(reload(&buyers).await?.name, "Renamed");

    Ok(())
}
