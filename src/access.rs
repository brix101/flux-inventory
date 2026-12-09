use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use laravel::db;
use laravel::model::{create, joined, update};
use laravel::validation::invalid;
use serde::{Deserialize, Serialize, Serializer};

use crate::audit::{self, Audited, Record};
use crate::models::{Company, CompanyUser, Group, GroupPermission, GroupUser, PermissionOverride, User};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "lowercase")]
pub enum App {
    General,
    Inventory,
    Purchase,
    Sales,
    Settings,
}

impl App {
    pub const ALL: [App; 5] = [App::General, App::Inventory, App::Purchase, App::Sales, App::Settings];

    pub fn key(self) -> &'static str {
        match self {
            App::General => "general",
            App::Inventory => "inventory",
            App::Purchase => "purchase",
            App::Sales => "sales",
            App::Settings => "settings",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            App::General => "General",
            App::Inventory => "Inventory",
            App::Purchase => "Purchase",
            App::Sales => "Sales",
            App::Settings => "Settings",
        }
    }

    pub fn from_key(key: &str) -> Option<App> {
        App::ALL.into_iter().find(|app| app.key() == key)
    }
}

macro_rules! permissions {
    ($($variant:ident => $name:literal, $app:ident, $label:literal;)*) => {
        /// Every permission the app checks. Tables store the name, so renaming one
        /// needs a migration that renames the stored rows too.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Permission { $($variant),* }

        impl Permission {
            pub const ALL: &[Permission] = &[$(Permission::$variant),*];

            pub fn name(self) -> &'static str {
                match self { $(Permission::$variant => $name),* }
            }

            pub fn app(self) -> App {
                match self { $(Permission::$variant => App::$app),* }
            }

            pub fn label(self) -> &'static str {
                match self { $(Permission::$variant => $label),* }
            }
        }
    };
}

permissions! {
    DashboardView => "dashboard:view", General, "View the dashboard";
    DataExport => "data:export", General, "Export lists to Excel";
    PartnersEdit => "partners:edit", General, "Edit shared contacts (all companies)";

    ProductsView => "products:view", Inventory, "View products";
    ProductsCreate => "products:create", Inventory, "Add products";
    ProductsEdit => "products:edit", Inventory, "Edit this company's product settings";
    ProductsDelete => "products:delete", Inventory, "Remove products from this company";
    CatalogEdit => "catalog:edit", Inventory, "Edit shared products (all companies)";
    CategoriesView => "categories:view", Inventory, "View categories";
    CategoriesCreate => "categories:create", Inventory, "Add categories";
    CategoriesEdit => "categories:edit", Inventory, "Edit categories";
    CategoriesDelete => "categories:delete", Inventory, "Delete categories";
    LocationsView => "locations:view", Inventory, "View locations";
    LocationsCreate => "locations:create", Inventory, "Add locations";
    LocationsEdit => "locations:edit", Inventory, "Edit locations";
    LocationsDelete => "locations:delete", Inventory, "Delete locations";
    StockLevelsView => "stock-levels:view", Inventory, "View stock";
    StockLevelsEdit => "stock-levels:edit", Inventory, "Edit reorder levels";
    StockMovementsView => "stock-movements:view", Inventory, "View stock moves";
    StockMovementsCreate => "stock-movements:create", Inventory, "Receive stock";
    StockMovementsTransfer => "stock-movements:transfer", Inventory, "Transfer stock";
    StockMovementsAdjust => "stock-movements:adjust", Inventory, "Adjust stock";

    SuppliersView => "suppliers:view", Purchase, "View suppliers";
    SuppliersCreate => "suppliers:create", Purchase, "Add suppliers";
    SuppliersEdit => "suppliers:edit", Purchase, "Edit suppliers";
    SuppliersDelete => "suppliers:delete", Purchase, "Delete suppliers";
    PurchaseOrdersView => "purchase-orders:view", Purchase, "View purchase orders";
    PurchaseOrdersCreate => "purchase-orders:create", Purchase, "Create purchase orders";
    PurchaseOrdersEdit => "purchase-orders:edit", Purchase, "Edit purchase orders";
    PurchaseOrdersApprove => "purchase-orders:approve", Purchase, "Approve purchase orders";
    PurchaseOrdersReceive => "purchase-orders:receive", Purchase, "Receive purchase orders";
    PurchaseOrdersCancel => "purchase-orders:cancel", Purchase, "Cancel purchase orders";
    RequisitionsView => "requisitions:view", Purchase, "View requisitions";
    RequisitionsCreate => "requisitions:create", Purchase, "Create requisitions";
    RequisitionsEdit => "requisitions:edit", Purchase, "Edit requisitions";
    RequisitionsApprove => "requisitions:approve", Purchase, "Approve requisitions";
    RequisitionsReject => "requisitions:reject", Purchase, "Reject requisitions";
    RequisitionsFulfill => "requisitions:fulfill", Purchase, "Fulfill requisitions";
    RequisitionsCancel => "requisitions:cancel", Purchase, "Cancel requisitions";

    CustomersView => "customers:view", Sales, "View customers";
    CustomersCreate => "customers:create", Sales, "Add customers";
    CustomersEdit => "customers:edit", Sales, "Edit customers";
    CustomersDelete => "customers:delete", Sales, "Delete customers";
    PricelistsView => "pricelists:view", Sales, "View pricelists";
    PricelistsCreate => "pricelists:create", Sales, "Add pricelists";
    PricelistsEdit => "pricelists:edit", Sales, "Edit pricelists";
    PricelistsDelete => "pricelists:delete", Sales, "Delete pricelists";
    QuotationsView => "quotations:view", Sales, "View own quotations";
    QuotationsViewAll => "quotations:view-all", Sales, "View everyone's quotations";
    QuotationsCreate => "quotations:create", Sales, "Create quotations";
    QuotationsEdit => "quotations:edit", Sales, "Edit quotations";
    QuotationsSend => "quotations:send", Sales, "Send quotations";
    QuotationsConfirm => "quotations:confirm", Sales, "Confirm quotations";
    QuotationsCancel => "quotations:cancel", Sales, "Cancel quotations";
    QuotationsDelete => "quotations:delete", Sales, "Delete quotations";

    UsersView => "users:view", Settings, "View users";
    UsersManage => "users:manage", Settings, "Invite users and change their access";
    RolesManage => "roles:manage", Settings, "Manage groups";
    SettingsView => "settings:view", Settings, "View company settings";
    SettingsEdit => "settings:edit", Settings, "Edit company settings";
    AuditView => "audit:view", Settings, "View the audit log";
}

impl Permission {
    pub fn from_name(name: &str) -> Option<Permission> {
        Permission::ALL.iter().copied().find(|p| p.name() == name)
    }
}

impl Serialize for Permission {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// The groups every new company starts with. `key` marks them as default: they can be
/// edited but not deleted. Each app's levels are ordered, and a higher level implies the
/// one below it.
pub struct DefaultGroup {
    pub key: &'static str,
    pub app: Option<App>,
    pub level: i32,
    pub name: &'static str,
    pub implies: &'static [&'static str],
    pub permissions: &'static [Permission],
}

pub const ADMINISTRATOR: &str = "settings_admin";

use Permission::*;

pub const DEFAULT_GROUPS: &[DefaultGroup] = &[
    DefaultGroup {
        key: "viewer",
        app: None,
        level: 0,
        name: "Viewer",
        implies: &[],
        permissions: &[
            DashboardView,
            ProductsView,
            CategoriesView,
            LocationsView,
            StockLevelsView,
            StockMovementsView,
            SuppliersView,
            PurchaseOrdersView,
            RequisitionsView,
            CustomersView,
            PricelistsView,
            QuotationsView,
            QuotationsViewAll,
        ],
    },
    DefaultGroup {
        key: "inventory_user",
        app: Some(App::Inventory),
        level: 1,
        name: "User",
        implies: &[],
        permissions: &[
            DashboardView,
            ProductsView,
            CategoriesView,
            LocationsView,
            StockLevelsView,
            StockMovementsView,
            StockMovementsCreate,
            StockMovementsTransfer,
        ],
    },
    DefaultGroup {
        key: "inventory_manager",
        app: Some(App::Inventory),
        level: 2,
        name: "Manager",
        implies: &["inventory_user"],
        permissions: &[
            ProductsCreate,
            ProductsEdit,
            ProductsDelete,
            CatalogEdit,
            CategoriesCreate,
            CategoriesEdit,
            CategoriesDelete,
            LocationsCreate,
            LocationsEdit,
            LocationsDelete,
            StockLevelsEdit,
            StockMovementsAdjust,
            DataExport,
        ],
    },
    DefaultGroup {
        key: "purchase_user",
        app: Some(App::Purchase),
        level: 1,
        name: "User",
        implies: &[],
        permissions: &[
            DashboardView,
            ProductsView,
            SuppliersView,
            SuppliersCreate,
            SuppliersEdit,
            PurchaseOrdersView,
            PurchaseOrdersCreate,
            PurchaseOrdersEdit,
            RequisitionsView,
            RequisitionsCreate,
            RequisitionsEdit,
        ],
    },
    DefaultGroup {
        key: "purchase_manager",
        app: Some(App::Purchase),
        level: 2,
        name: "Manager",
        implies: &["purchase_user"],
        permissions: &[
            SuppliersDelete,
            PurchaseOrdersApprove,
            PurchaseOrdersReceive,
            PurchaseOrdersCancel,
            RequisitionsApprove,
            RequisitionsReject,
            RequisitionsFulfill,
            RequisitionsCancel,
            PartnersEdit,
            DataExport,
        ],
    },
    DefaultGroup {
        key: "sales_own",
        app: Some(App::Sales),
        level: 1,
        name: "User: own documents",
        implies: &[],
        permissions: &[
            DashboardView,
            ProductsView,
            CustomersView,
            CustomersCreate,
            CustomersEdit,
            PricelistsView,
            QuotationsView,
            QuotationsCreate,
            QuotationsEdit,
            QuotationsSend,
            QuotationsConfirm,
            QuotationsCancel,
        ],
    },
    DefaultGroup {
        key: "sales_all",
        app: Some(App::Sales),
        level: 2,
        name: "User: all documents",
        implies: &["sales_own"],
        permissions: &[QuotationsViewAll],
    },
    DefaultGroup {
        key: "sales_manager",
        app: Some(App::Sales),
        level: 3,
        name: "Manager",
        implies: &["sales_all"],
        permissions: &[
            CustomersDelete,
            PricelistsCreate,
            PricelistsEdit,
            PricelistsDelete,
            QuotationsDelete,
            PartnersEdit,
            DataExport,
        ],
    },
    DefaultGroup {
        key: ADMINISTRATOR,
        app: Some(App::Settings),
        level: 1,
        name: "Administrator",
        implies: &[],
        permissions: &[
            DashboardView,
            UsersView,
            UsersManage,
            RolesManage,
            SettingsView,
            SettingsEdit,
            AuditView,
            DataExport,
        ],
    },
];

/// Gives a new company its default groups. Call it wherever a company is created.
pub async fn create_default_groups(company: &Company) -> laravel::Result<()> {
    audit::transaction(async || {
        let mut ids = HashMap::new();

        for default in DEFAULT_GROUPS {
            let group = create!(Group {
                company_id: company.id,
                key: Some(default.key),
                name: default.name,
                app: default.app.map(App::key),
                level: default.level,
            })
            .await?;

            set_group_permissions(&group, default.permissions).await?;
            let implied: Vec<i64> = default.implies.iter().map(|key| ids[key]).collect();
            set_group_implies(&group, &implied).await?;

            ids.insert(default.key, group.id);
        }

        Ok(())
    })
    .await
}

/// Where a user's permissions in one company come from.
#[derive(Debug, Default, Serialize)]
pub struct Grants {
    /// Each permission the user's groups give, with the names of the groups that give it.
    pub from_groups: BTreeMap<Permission, Vec<String>>,
    /// Per-user overrides: `true` grants, `false` denies.
    pub overrides: BTreeMap<Permission, bool>,
}

impl Grants {
    pub fn allows(&self, permission: Permission) -> bool {
        match self.overrides.get(&permission) {
            Some(granted) => *granted,
            None => self.from_groups.contains_key(&permission),
        }
    }

    pub fn effective(&self) -> BTreeSet<Permission> {
        Permission::ALL.iter().copied().filter(|p| self.allows(*p)).collect()
    }
}

/// The user's permissions in a company, loaded once per request. Nothing is shared
/// between requests, so a group change applies from the next request on.
#[laravel::once]
pub async fn grants(company_id: i64, user_id: i64) -> laravel::Result<Arc<Grants>> {
    let groups = Group::query()
        .filter(Group::company_id.eq(company_id))
        .with((Group::implies, Group::permissions))
        .get()
        .await?;
    let own = Group::query()
        .filter(Group::company_id.eq(company_id))
        .has_where(Group::users, User::id.eq(user_id))
        .pluck(Group::id)
        .await?;

    let by_id: HashMap<i64, &Group> = groups.iter().map(|g| (g.id, g)).collect();
    let overrides = PermissionOverride::query()
        .filter(PermissionOverride::company_id.eq(company_id) & PermissionOverride::user_id.eq(user_id))
        .get()
        .await?;

    Ok(Arc::new(grants_from(&by_id, own, &overrides)))
}

/// Every user's permissions in a company from the same rows [`grants`] reads, in a fixed number
/// of queries: for lists of members (who may view a record). Users with no groups or overrides
/// there are missing (they hold nothing); super admins are not special here.
pub async fn grants_by_user(company_id: i64) -> laravel::Result<HashMap<i64, Grants>> {
    let groups = Group::query()
        .filter(Group::company_id.eq(company_id))
        .with((Group::implies, Group::permissions, Group::users))
        .get()
        .await?;
    let overrides = PermissionOverride::query()
        .filter(PermissionOverride::company_id.eq(company_id))
        .get()
        .await?;
    let by_id: HashMap<i64, &Group> = groups.iter().map(|g| (g.id, g)).collect();

    let mut own: HashMap<i64, Vec<i64>> = HashMap::new();
    for group in &groups {
        for user in &group.users {
            own.entry(user.id).or_default().push(group.id);
        }
    }
    let mut overrides_of: HashMap<i64, Vec<PermissionOverride>> = HashMap::new();
    for row in overrides {
        overrides_of.entry(row.user_id).or_default().push(row);
    }

    let users: BTreeSet<i64> = own.keys().chain(overrides_of.keys()).copied().collect();
    Ok(users
        .into_iter()
        .map(|user_id| {
            let groups = own.remove(&user_id).unwrap_or_default();
            let overrides = overrides_of.remove(&user_id).unwrap_or_default();
            (user_id, grants_from(&by_id, groups, &overrides))
        })
        .collect())
}

/// One user's grants from their own groups (and the groups those imply) and their overrides.
fn grants_from(by_id: &HashMap<i64, &Group>, own: Vec<i64>, overrides: &[PermissionOverride]) -> Grants {
    let mut grants = Grants::default();
    for id in reachable(by_id, own) {
        let Some(group) = by_id.get(&id) else { continue };
        for row in &group.permissions {
            if let Some(permission) = Permission::from_name(&row.permission) {
                grants
                    .from_groups
                    .entry(permission)
                    .or_default()
                    .push(group.full_name());
            }
        }
    }
    for row in overrides {
        if let Some(permission) = Permission::from_name(&row.permission) {
            grants.overrides.insert(permission, row.granted);
        }
    }
    grants
}

/// These groups' ids and the ids of every group they imply, directly or further down.
fn reachable(by_id: &HashMap<i64, &Group>, start: Vec<i64>) -> BTreeSet<i64> {
    let mut reached = BTreeSet::new();
    let mut queue = start;
    while let Some(id) = queue.pop() {
        if reached.insert(id)
            && let Some(group) = by_id.get(&id)
        {
            queue.extend(group.implies.iter().map(|g| g.id));
        }
    }
    reached
}

/// Every permission that membership of these groups gives, including through implied groups.
pub async fn permissions_given_by(company_id: i64, group_ids: &[i64]) -> laravel::Result<BTreeSet<Permission>> {
    if group_ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let groups = Group::query()
        .filter(Group::company_id.eq(company_id))
        .with((Group::implies, Group::permissions))
        .get()
        .await?;
    let by_id: HashMap<i64, &Group> = groups.iter().map(|g| (g.id, g)).collect();

    Ok(reachable(&by_id, group_ids.to_vec())
        .into_iter()
        .filter_map(|id| by_id.get(&id))
        .flat_map(|group| &group.permissions)
        .filter_map(|row| Permission::from_name(&row.permission))
        .collect())
}

/// The permissions `actor` may hand out in the company: the ones they hold themselves, or all
/// of them for a super admin. Call it before changing anything, so a change to the actor's own
/// access in the same request doesn't count.
pub async fn grantable(actor: &User, company_id: i64) -> laravel::Result<BTreeSet<Permission>> {
    if actor.is_super_admin {
        return Ok(Permission::ALL.iter().copied().collect());
    }
    Ok(grants(company_id, actor.id).await?.effective())
}

/// The refusal for handing out permissions outside `grantable`, or `None` when all are inside.
pub fn beyond_own_access(
    grantable: &BTreeSet<Permission>,
    giving: impl IntoIterator<Item = Permission>,
) -> Option<String> {
    let missing: BTreeSet<Permission> = giving.into_iter().filter(|p| !grantable.contains(p)).collect();
    let labels: Vec<&str> = missing.iter().map(|p| p.label()).collect();
    (!labels.is_empty()).then(|| format!("You can't give access you don't have yourself: {}.", labels.join(", ")))
}

/// What the user may do in the company. Super admins may do everything.
pub async fn allows(user: &User, company: &Company, permission: Permission) -> laravel::Result<bool> {
    if user.is_super_admin {
        return Ok(true);
    }
    Ok(grants(company.id, user.id).await?.allows(permission))
}

/// The permission names to send to React, which uses them to hide buttons.
pub async fn effective_names(user: &User, company_id: i64) -> laravel::Result<Vec<&'static str>> {
    if user.is_super_admin {
        return Ok(Permission::ALL.iter().map(|p| p.name()).collect());
    }
    Ok(grants(company_id, user.id)
        .await?
        .effective()
        .into_iter()
        .map(Permission::name)
        .collect())
}

/// Refuses a change that would leave the company without a working Administrator: a member
/// of the Administrator group (directly or through a group that implies it) who isn't denied
/// `users:manage` by an override. Run it inside the transaction, after the change, so a
/// refusal rolls the change back.
pub async fn ensure_an_administrator(company_id: i64) -> laravel::Result<()> {
    if !has_an_administrator(company_id).await? {
        invalid!(groups => NEEDS_AN_ADMINISTRATOR);
    }
    Ok(())
}

pub const NEEDS_AN_ADMINISTRATOR: &str = "The company needs at least one Administrator.";

/// Whether the company has a working Administrator, as [`ensure_an_administrator`] counts them.
pub async fn has_an_administrator(company_id: i64) -> laravel::Result<bool> {
    let groups = Group::query()
        .filter(Group::company_id.eq(company_id))
        .with(Group::implies)
        .get()
        .await?;
    let Some(admin) = groups.iter().find(|g| g.key.as_deref() == Some(ADMINISTRATOR)) else {
        return Ok(true);
    };

    let mut granting = BTreeSet::from([admin.id]);
    loop {
        let before = granting.len();
        for group in &groups {
            if group.implies.iter().any(|g| granting.contains(&g.id)) {
                granting.insert(group.id);
            }
        }
        if granting.len() == before {
            break;
        }
    }

    let denied = PermissionOverride::query()
        .filter(
            PermissionOverride::company_id.eq(company_id)
                & PermissionOverride::permission.eq(Permission::UsersManage.name())
                & PermissionOverride::granted.eq(false),
        )
        .pluck(PermissionOverride::user_id)
        .await?;

    User::query()
        .has_where(User::groups, Group::id.is_in(granting.into_iter().collect::<Vec<_>>()))
        .filter(User::id.is_not_in(denied))
        .exists()
        .await
}

/// Puts the user in exactly these groups of the company, leaving other companies alone.
pub async fn set_user_groups(company: &Company, user: &User, group_ids: &[i64]) -> laravel::Result<()> {
    let before = group_names(company.id, user.id).await?;
    let current = Group::query()
        .filter(Group::company_id.eq(company.id))
        .has_where(Group::users, User::id.eq(user.id))
        .pluck(Group::id)
        .await?;

    let removed: Vec<i64> = current.iter().copied().filter(|id| !group_ids.contains(id)).collect();
    if !removed.is_empty() {
        user.groups().detach(removed).await?;
    }
    for id in group_ids.iter().filter(|id| !current.contains(id)) {
        user.groups()
            .attach((*id, joined!(GroupUser { company_id: company.id })))
            .await?;
    }
    record_groups_change(company.id, user, before).await
}

/// Puts the user in the group, if they aren't in it yet. Returns whether anything changed.
pub async fn add_to_group(group: &Group, user: &User) -> laravel::Result<bool> {
    let already = group.users().query().filter(User::id.eq(user.id)).exists().await?;
    if already {
        return Ok(false);
    }
    let before = group_names(group.company_id, user.id).await?;
    group
        .users()
        .attach((
            user,
            joined!(GroupUser {
                company_id: group.company_id
            }),
        ))
        .await?;
    record_groups_change(group.company_id, user, before).await?;
    Ok(true)
}

/// Takes the user out of the group, if they're in it. Returns whether anything changed.
pub async fn remove_from_group(group: &Group, user: &User) -> laravel::Result<bool> {
    let member = group.users().query().filter(User::id.eq(user.id)).exists().await?;
    if !member {
        return Ok(false);
    }
    let before = group_names(group.company_id, user.id).await?;
    group.users().detach(user).await?;
    record_groups_change(group.company_id, user, before).await?;
    Ok(true)
}

/// Deletes the group. Its members, the groups that include it, and its own permissions and
/// includes are changed one by one first, so each history says what was lost.
pub async fn delete_group(group: Group) -> laravel::Result<()> {
    audit::transaction(async || {
        for member in group.users().get().await? {
            remove_from_group(&group, &member).await?;
        }
        let including = Group::query()
            .filter(Group::company_id.eq(group.company_id))
            .has_where(Group::implies, Group::id.eq(group.id))
            .get()
            .await?;
        for parent in including {
            let kept: Vec<i64> = parent
                .implies()
                .get()
                .await?
                .iter()
                .map(|g| g.id)
                .filter(|id| *id != group.id)
                .collect();
            set_group_implies(&parent, &kept).await?;
        }
        set_group_permissions(&group, &[]).await?;
        set_group_implies(&group, &[]).await?;
        group.delete().await
    })
    .await
}

/// Makes the user a member of the company, with no groups yet.
pub async fn add_member(company: &Company, user: &User, is_default: bool) -> laravel::Result<()> {
    company
        .users()
        .attach((user, joined!(CompanyUser { is_default })))
        .await?;
    audit::change(
        user_record(company.id, user),
        "user.joined",
        "Company",
        None,
        Some(company.name.clone()),
    )
    .await
}

/// The record a user's access changes are logged on: the user, in one company.
pub fn user_record(company_id: i64, user: &User) -> Record {
    Record::new("user", user.id, &user.name, Some(company_id))
}

pub const USER_ACCESS_CHANGED: &str = "user.access_changed";
pub const GROUP_CHANGED: &str = "group.changed";

/// The user's groups in the company as people read them, or `None` when they have none.
async fn group_names(company_id: i64, user_id: i64) -> laravel::Result<Option<String>> {
    let groups = Group::query()
        .filter(Group::company_id.eq(company_id))
        .has_where(Group::users, User::id.eq(user_id))
        .get()
        .await?;
    let mut names: Vec<String> = groups.iter().map(Group::full_name).collect();
    names.sort();
    Ok(joined_or_none(names))
}

async fn record_groups_change(company_id: i64, user: &User, before: Option<String>) -> laravel::Result<()> {
    let after = group_names(company_id, user.id).await?;
    audit::change(
        user_record(company_id, user),
        USER_ACCESS_CHANGED,
        "Groups",
        before,
        after,
    )
    .await
}

fn joined_or_none(items: Vec<String>) -> Option<String> {
    (!items.is_empty()).then(|| items.join(", "))
}

fn permission_labels(names: impl IntoIterator<Item = String>) -> Option<String> {
    let mut permissions: Vec<Permission> = names.into_iter().filter_map(|n| Permission::from_name(&n)).collect();
    permissions.sort();
    joined_or_none(permissions.iter().map(|p| p.label().to_owned()).collect())
}

pub async fn set_group_permissions(group: &Group, permissions: &[Permission]) -> laravel::Result<()> {
    let rows = group.permissions().get().await?;
    let before = permission_labels(rows.iter().map(|row| row.permission.clone()));
    let after = permission_labels(permissions.iter().map(|p| p.name().to_owned()));
    for row in &rows {
        if !permissions.iter().any(|p| p.name() == row.permission) {
            row.clone().delete().await?;
        }
    }
    for permission in permissions {
        if !rows.iter().any(|row| row.permission == permission.name()) {
            create!(GroupPermission {
                group_id: group.id,
                permission: permission.name(),
            })
            .await?;
        }
    }
    audit::change(group.audit_record().await?, GROUP_CHANGED, "Permissions", before, after).await
}

pub async fn set_group_implies(group: &Group, implied_ids: &[i64]) -> laravel::Result<()> {
    let before = implied_names(group).await?;
    let current = group
        .implies()
        .get()
        .await?
        .into_iter()
        .map(|g| g.id)
        .collect::<Vec<_>>();
    let removed: Vec<i64> = current.iter().copied().filter(|id| !implied_ids.contains(id)).collect();
    if !removed.is_empty() {
        group.implies().detach(removed).await?;
    }
    for id in implied_ids
        .iter()
        .filter(|id| !current.contains(id) && **id != group.id)
    {
        group
            .implies()
            .attach((*id, db::values! { company_id: group.company_id }))
            .await?;
    }
    let after = implied_names(group).await?;
    audit::change(group.audit_record().await?, GROUP_CHANGED, "Includes", before, after).await
}

async fn implied_names(group: &Group) -> laravel::Result<Option<String>> {
    let mut names: Vec<String> = group.implies().get().await?.iter().map(Group::full_name).collect();
    names.sort();
    Ok(joined_or_none(names))
}

/// Replaces the user's overrides in the company with these grants and denials.
pub async fn set_overrides(
    company: &Company,
    user: &User,
    overrides: &BTreeMap<Permission, bool>,
) -> laravel::Result<()> {
    let rows = PermissionOverride::query()
        .filter(PermissionOverride::company_id.eq(company.id) & PermissionOverride::user_id.eq(user.id))
        .get()
        .await?;
    let before = overrides_summary(
        rows.iter()
            .filter_map(|row| Permission::from_name(&row.permission).map(|p| (p, row.granted)))
            .collect(),
    );

    for mut row in rows.iter().cloned() {
        match Permission::from_name(&row.permission).and_then(|p| overrides.get(&p)) {
            None => row.delete().await?,
            Some(granted) if *granted != row.granted => {
                update!(row { granted: *granted }).await?;
            }
            Some(_) => {}
        }
    }
    for (permission, granted) in overrides {
        if !rows.iter().any(|row| row.permission == permission.name()) {
            create!(PermissionOverride {
                company_id: company.id,
                user_id: user.id,
                permission: permission.name(),
                granted: *granted,
            })
            .await?;
        }
    }
    let after = overrides_summary(overrides.clone());
    audit::change(
        user_record(company.id, user),
        USER_ACCESS_CHANGED,
        "Overrides",
        before,
        after,
    )
    .await
}

/// "Granted: Adjust stock; Denied: Confirm quotations", or `None` without overrides.
fn overrides_summary(overrides: BTreeMap<Permission, bool>) -> Option<String> {
    let labels = |granted: bool| -> Vec<&str> {
        overrides
            .iter()
            .filter(|(_, g)| **g == granted)
            .map(|(p, _)| p.label())
            .collect()
    };
    let mut parts = Vec::new();
    for (granted, title) in [(true, "Granted"), (false, "Denied")] {
        let names = labels(granted);
        if !names.is_empty() {
            parts.push(format!("{title}: {}", names.join(", ")));
        }
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}
