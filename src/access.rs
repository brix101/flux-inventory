use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use laravel::db;
use laravel::model::{create, joined, update};
use laravel::validation::invalid;
use serde::{Serialize, Serializer};

use crate::models::{Company, Group, GroupPermission, GroupUser, PermissionOverride, User};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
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
        ],
    },
];

/// Gives a new company its default groups. Call it wherever a company is created.
pub async fn create_default_groups(company: &Company) -> laravel::Result<()> {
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

        for permission in default.permissions {
            create!(GroupPermission {
                group_id: group.id,
                permission: permission.name(),
            })
            .await?;
        }

        for implied in default.implies {
            group
                .implies()
                .attach((ids[implied], db::values! { company_id: company.id }))
                .await?;
        }

        ids.insert(default.key, group.id);
    }

    Ok(())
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
    let mut reached = BTreeSet::new();
    let mut queue = own;
    while let Some(id) = queue.pop() {
        if reached.insert(id)
            && let Some(group) = by_id.get(&id)
        {
            queue.extend(group.implies.iter().map(|g| g.id));
        }
    }

    let mut grants = Grants::default();
    for id in reached {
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

    let overrides = PermissionOverride::query()
        .filter(PermissionOverride::company_id.eq(company_id) & PermissionOverride::user_id.eq(user_id))
        .get()
        .await?;
    for row in overrides {
        if let Some(permission) = Permission::from_name(&row.permission) {
            grants.overrides.insert(permission, row.granted);
        }
    }

    Ok(Arc::new(grants))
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

/// Refuses a change that would leave the company without anyone in the Administrator
/// group (directly or through a group that implies it). Run it inside the transaction,
/// after the change, so a refusal rolls the change back.
pub async fn ensure_an_administrator(company_id: i64) -> laravel::Result<()> {
    let groups = Group::query()
        .filter(Group::company_id.eq(company_id))
        .with(Group::implies)
        .get()
        .await?;
    let Some(admin) = groups.iter().find(|g| g.key.as_deref() == Some(ADMINISTRATOR)) else {
        return Ok(());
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

    let has_admin = User::query()
        .has_where(User::groups, Group::id.is_in(granting.into_iter().collect::<Vec<_>>()))
        .exists()
        .await?;
    if !has_admin {
        invalid!(groups => "The company needs at least one Administrator.");
    }
    Ok(())
}

/// Puts the user in exactly these groups of the company, leaving other companies alone.
pub async fn set_user_groups(company: &Company, user: &User, group_ids: &[i64]) -> laravel::Result<()> {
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
    Ok(())
}

pub async fn set_group_permissions(group: &Group, permissions: &[Permission]) -> laravel::Result<()> {
    let rows = group.permissions().get().await?;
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
    Ok(())
}

pub async fn set_group_implies(group: &Group, implied_ids: &[i64]) -> laravel::Result<()> {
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
    Ok(())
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
    Ok(())
}
