use laravel::auth::Authenticated;
use laravel::db::{self, col};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;

use crate::access::{self, App, ApprovalLimit, Permission};
use crate::audit;
use crate::http::handlers::settings::{GroupSummary, apps, company_groups, parse_permissions, permission_catalogue};
use crate::list::{GroupCount, GroupHeader, group_key, headers, page_size};
use crate::models::{Company, CompanyPolicy, Group, GroupPermission, User};

#[laravel::input]
#[validate(authenticated)]
pub struct GroupForm {
    #[validate(required, max_length(100))]
    name: String,
    app: Option<App>,
    #[serde(default)]
    #[validate(min_value(0), max_value(99))]
    level: i32,
    #[serde(default)]
    #[validate(max_items(100))]
    permissions: Vec<String>,
    #[serde(default)]
    #[validate(
        bail,
        max_items(50),
        each(exists(Group::id, filter = Group::company_id.eq(route::<Company>("company")))),
    )]
    implies: Vec<i64>,
    /// The most a member may approve a purchase order for through this group, in the company's
    /// currency; empty is no limit. Counts only while the group gives `purchase-orders:approve`.
    #[validate(decimal(0, 2), min_value(0), max_value(999999999999.99), label = "PO approval limit")]
    po_approval_limit: Option<Decimal>,
}

impl GroupForm {
    fn app_key(&self) -> Option<&'static str> {
        self.app.map(App::key)
    }

    fn limit(&self) -> ApprovalLimit {
        self.po_approval_limit
            .clone()
            .map_or(ApprovalLimit::Unlimited, ApprovalLimit::UpTo)
    }
}

#[laravel::query]
#[derive(Serialize)]
pub struct GroupFilters {
    #[validate(max_length(100))]
    search: Option<String>,
    app: Option<App>,
    #[validate(one_of("app"))]
    group_by: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    per_page: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GroupRow {
    #[serde(flatten)]
    group: GroupSummary,
    member_count: u64,
    permission_count: u64,
    /// The row's app key (`"none"` outside an app) when the list is grouped by app.
    #[serde(skip_serializing_if = "Option::is_none")]
    group_key: Option<String>,
}

#[derive(Serialize)]
struct Member {
    id: i64,
    name: String,
    email: String,
}

pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<GroupFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RolesManage))
        .await?;

    let grouped = filters.group_by.is_some();
    let groups = query(&company, &filters)
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1)
        .appends(&filters)
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/settings/groups", company.code))
        .map(|group| GroupRow {
            member_count: group.users.count(),
            permission_count: group.permissions.count(),
            group_key: grouped.then(|| group_key(group.app.as_deref())),
            group: GroupSummary::from(&group),
        });

    let group_headers = if grouped {
        let page_keys = groups.items().iter().filter_map(|row| row.group_key.clone());
        app_headers(filtered(&company, &filters), page_keys).await?
    } else {
        Vec::new()
    };

    Ok(inertia::render(
        "settings/groups/Index",
        props! {
            "company" => company,
            "groups" => groups,
            // Not `groups`, the contract's name: that is the paginator here.
            "groupHeaders" => group_headers,
            "filters" => filters,
            "apps" => apps(),
        },
    ))
}

/// The company's groups matching the list's search and app filter, unordered.
fn filtered(company: &Company, filters: &GroupFilters) -> db::Builder<Group> {
    // The list shows "Sales: Manager", so a search for "sales" also finds the Sales groups.
    let apps_named = |term: &str| -> Vec<&'static str> {
        let term = term.to_lowercase();
        App::ALL
            .into_iter()
            .filter(|app| app.label().to_lowercase().contains(&term))
            .map(App::key)
            .collect()
    };
    Group::query()
        .filter(Group::company_id.eq(company.id))
        .when_some(filters.search.as_deref(), |q, term| {
            q.filter(Group::name.contains(term) | Group::app.is_in(apps_named(term)))
        })
        .when_some(filters.app, |q, app| q.filter(Group::app.eq(app.key())))
}

/// The list's groups in page order, with their member and permission counts: the Groups page and
/// its export share it.
pub(crate) fn query(company: &Company, filters: &GroupFilters) -> db::Builder<Group> {
    // In `App` order like `company_groups` (groups outside an app last: Postgres sorts nulls last),
    // then level. That is already the Group by app order, so grouping only adds the headers.
    let app_order: Vec<&str> = App::ALL.into_iter().map(App::key).collect();
    filtered(company, filters)
        .with_count(Group::users)
        .with_count(Group::permissions)
        .order_by(db::raw!("array_position(array[{...app_order}]::text[], app)"))
        .order_by(Group::level)
        .order_by(Group::name)
        .order_by(Group::id)
}

/// The list's filters in words, for the export's history entry: `Search "stock"; App Sales;
/// grouped by App`, or `No filters`.
pub(crate) fn describe(filters: &GroupFilters) -> String {
    let mut parts = Vec::new();
    if let Some(term) = &filters.search {
        parts.push(format!("Search \"{term}\""));
    }
    if let Some(app) = filters.app {
        parts.push(format!("App {}", app.label()));
    }
    if filters.group_by.is_some() {
        parts.push("grouped by App".to_owned());
    }
    if parts.is_empty() {
        "No filters".to_owned()
    } else {
        parts.join("; ")
    }
}

/// The headers for the apps on this page, in page order, with their counts across every page
/// from one grouped query on the list's own filters.
async fn app_headers(
    filtered: db::Builder<Group>,
    page_keys: impl IntoIterator<Item = String>,
) -> laravel::Result<Vec<GroupHeader>> {
    let counts: Vec<GroupCount<Option<String>>> = filtered
        .select_column(Group::app)
        .select((Group::app.expr().alias("key"), col("*").count().alias("count")))
        .group_by([Group::app])
        .get()
        .await?;
    let counts = counts.into_iter().map(|row| (group_key(row.key), row.count)).collect();

    Ok(headers(page_keys, &counts, |key| {
        App::from_key(key).map_or("No app", App::label).to_owned()
    }))
}

pub async fn create(user: Authenticated<User>, company: Company) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RolesManage))
        .await?;

    let groups = company_groups(company.id).await?;

    Ok(inertia::render(
        "settings/groups/Form",
        props! {
            "company" => company,
            "group" => None::<GroupSummary>,
            "poApprovalLimit" => None::<Decimal>,
            "groupPermissions" => Vec::<String>::new(),
            "implies" => Vec::<i64>::new(),
            "members" => Vec::<Member>::new(),
            "candidates" => Vec::<Member>::new(),
            "groups" => groups.iter().map(GroupSummary::from).collect::<Vec<_>>(),
            "apps" => apps(),
            "permissions" => permission_catalogue(),
        },
    ))
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<GroupForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RolesManage))
        .await?;
    ensure_an_app_or_none(&form)?;
    let permissions = parsed_permissions(&form)?;

    let group = audit::transaction(async || {
        let own = access::lock_access(&company, &user, Permission::RolesManage).await?;
        ensure_unique_name(&company, &form, None).await?;
        ensure_within_own_access(&own, &company, None, &form, &permissions).await?;
        let group = create!(Group {
            company_id: company.id,
            name: &form.name,
            app: form.app_key(),
            level: form.level,
            po_approval_limit: form.po_approval_limit.clone(),
        })
        .await?;
        access::set_group_permissions(&group, &permissions).await?;
        access::set_group_implies(&group, &form.implies).await?;
        Ok(group)
    })
    .await?;

    inertia::flash("toast", format!("Group {} created.", group.full_name()))?;

    Ok(Redirect::to(format!("/{}/settings/groups/{}", company.code, group.id)))
}

pub async fn edit(user: Authenticated<User>, company: Company, group: Group) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RolesManage))
        .await?;

    let groups = company_groups(company.id).await?;
    let group_permissions = group.permissions().pluck(GroupPermission::permission).await?;
    let implies: Vec<i64> = group.implies().get().await?.iter().map(|g| g.id).collect();
    let members = group.users().query().order_by(User::name).get().await?;
    let candidates = company
        .users()
        .query()
        .filter(User::id.is_not_in(members.iter().map(|m| m.id).collect::<Vec<_>>()))
        .order_by(User::name)
        .get()
        .await?;
    let to_member = |u: User| Member {
        id: u.id,
        name: u.name,
        email: u.email,
    };

    let (company_id, group_id) = (company.id, group.id);

    Ok(inertia::render(
        "settings/groups/Form",
        props! {
            "history" => inertia::defer(async move || audit::history(company_id, "group", group_id).await).rescue(),
            "company" => company,
            "group" => Some(GroupSummary::from(&group)),
            "poApprovalLimit" => group.po_approval_limit.as_ref().map(|limit| limit.with_scale(2)),
            "groupPermissions" => group_permissions,
            "implies" => implies,
            "members" => members.into_iter().map(to_member).collect::<Vec<_>>(),
            "candidates" => candidates.into_iter().map(to_member).collect::<Vec<_>>(),
            "groups" => groups.iter().filter(|g| g.id != group.id).map(GroupSummary::from).collect::<Vec<_>>(),
            "apps" => apps(),
            "permissions" => permission_catalogue(),
        },
    ))
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    group: Group,
    Valid(form): Valid<GroupForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RolesManage))
        .await?;
    ensure_an_app_or_none(&form)?;
    let permissions = parsed_permissions(&form)?;

    let group = audit::transaction(async || {
        let own = access::lock_access(&company, &user, Permission::RolesManage).await?;
        // As the group is now, under the lock: another save may have changed it since it was bound.
        let mut group = Group::find_or_fail(group.id).await?;
        ensure_unique_name(&company, &form, Some(group.id)).await?;
        ensure_within_own_access(&own, &company, Some(&group), &form, &permissions).await?;
        update!(group {
            name: &form.name,
            app: form.app_key(),
            level: form.level,
            po_approval_limit: form.po_approval_limit.clone(),
        })
        .await?;
        access::set_group_permissions(&group, &permissions).await?;
        access::set_group_implies(&group, &form.implies).await?;
        access::ensure_an_administrator(company.id).await?;
        Ok(group)
    })
    .await?;

    inertia::flash("toast", format!("Group {} saved.", group.full_name()))?;

    Ok(Redirect::back())
}

pub async fn destroy(user: Authenticated<User>, company: Company, group: Group) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RolesManage))
        .await?;
    if group.is_default() {
        invalid!(group => "Default groups can be edited but not deleted.");
    }

    let name = group.full_name();
    audit::transaction(async || {
        access::lock_access(&company, &user, Permission::RolesManage).await?;
        let group = Group::find_or_fail(group.id).await?;
        access::delete_group(group).await?;
        access::ensure_an_administrator(company.id).await
    })
    .await?;

    inertia::flash("toast", format!("Group {name} deleted."))?;

    Ok(Redirect::to(format!("/{}/settings/groups", company.code)))
}

/// Refuses "general", which holds permissions but isn't an app a group belongs to.
fn ensure_an_app_or_none(form: &GroupForm) -> laravel::Result<()> {
    if form.app == Some(App::General) {
        invalid!(app => "Pick one of the apps, or none.");
    }
    Ok(())
}

fn parsed_permissions(form: &GroupForm) -> laravel::Result<Vec<Permission>> {
    match parse_permissions(&form.permissions) {
        Ok(permissions) => Ok(permissions),
        Err(name) => invalid!(permissions => format!("Unknown permission {name}.")),
    }
}

/// Refuses permissions and implied groups the editor doesn't hold themselves. What the group
/// already gives may stay, so an editor can still rename a group that gives more than they have.
/// Runs under [`access::lock_access`], with the group as it is now.
async fn ensure_within_own_access(
    own: &access::OwnAccess,
    company: &Company,
    group: Option<&Group>,
    form: &GroupForm,
    permissions: &[Permission],
) -> laravel::Result<()> {
    // A group deleted meanwhile is refused, not a foreign key error.
    if !access::groups_still_exist(company.id, &form.implies).await? {
        invalid!(implies => access::GROUP_GONE);
    }
    let (current_permissions, current_implies) = match group {
        Some(group) => (
            group.permissions().pluck(GroupPermission::permission).await?,
            group.implies().get().await?.iter().map(|g| g.id).collect(),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let added = permissions
        .iter()
        .copied()
        .filter(|p| !current_permissions.iter().any(|name| name == p.name()));
    if let Some(refusal) = own.beyond(added) {
        invalid!(permissions => refusal);
    }

    let added_implies: Vec<i64> = form
        .implies
        .iter()
        .copied()
        .filter(|id| !current_implies.contains(id) && Some(*id) != group.map(|g| g.id))
        .collect();
    let giving = access::permissions_given_by(company.id, &added_implies).await?;
    if let Some(refusal) = own.beyond(giving) {
        invalid!(implies => refusal);
    }

    // The limit is checked when the group starts giving approve or its limit changes; one it
    // already gives may stay, like its permissions.
    let approve = Permission::PurchaseOrdersApprove;
    let gave_approve = current_permissions.iter().any(|name| name == approve.name());
    let limit_changed = group.is_none_or(|group| group.po_approval_limit != form.po_approval_limit);
    if permissions.contains(&approve) && (!gave_approve || limit_changed) {
        if own.po_approval_limit().is_none() {
            invalid!(po_approval_limit => access::CANT_SET_A_LIMIT);
        }
        if let Some(refusal) = own.beyond_limit(&form.limit()) {
            invalid!(po_approval_limit => refusal);
        }
    }
    if let Some(refusal) = own.groups_beyond_limit(company.id, &added_implies).await? {
        invalid!(implies => refusal);
    }
    Ok(())
}

async fn ensure_unique_name(company: &Company, form: &GroupForm, except: Option<i64>) -> laravel::Result<()> {
    let app = match form.app_key() {
        Some(app) => Group::app.eq(app),
        None => Group::app.is_null(),
    };
    let taken = Group::query()
        .filter(Group::company_id.eq(company.id) & Group::name.eq(&form.name) & app)
        .filter(Group::id.ne(except.unwrap_or(0)))
        .exists()
        .await?;
    if taken {
        invalid!(name => "Another group in this app already has this name.");
    }
    Ok(())
}
