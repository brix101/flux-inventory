//! A company's locations ("WH/Shelf A"), listed with their warehouses. Lock order for writes that
//! touch both: the warehouse before its locations (archiving a warehouse locks it, then its
//! locations), so a restore or a move into it can't slip past the check. The stock engine checks
//! only `location.active`, so these rules keep every active location in an active warehouse.

use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db::{self, Expr, col};
use laravel::http::Method;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::{ValidatesRequest, invalid};
use serde::Serialize;

use crate::access::Permission;
use crate::audit;
use crate::list::{GroupCount, group_key, headers, page_size, search_term};
use crate::models::{Company, CompanyPolicy, Location, Receipt, StockLevel, StockMove, User, Warehouse};
use crate::unique::explain_unique_violation;

#[laravel::input]
pub struct LocationForm {
    #[validate(required, max_length(100))]
    name: String,
    #[validate(required)]
    warehouse_id: i64,
}

/// Creating needs `locations:create`, changing `locations:edit`; refused before the form is read.
impl ValidatesRequest for LocationForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        may(request, writing_permission(request)).await
    }
}

/// `locations:create` for a POST (a new record), `locations:edit` for a PUT.
pub(super) fn writing_permission(request: &Request) -> Permission {
    if request.method() == Method::POST {
        Permission::LocationsCreate
    } else {
        Permission::LocationsEdit
    }
}

/// Whether the signed-in user holds `permission` in the URL's company.
pub(super) async fn may(request: &Request, permission: Permission) -> laravel::Result<bool> {
    let Some(user) = request.user::<User>().await? else {
        return Ok(false);
    };
    let company: Company = request.model("company").await?;
    user.can(CompanyPolicy::allows, (&company, &permission)).await
}

#[laravel::query]
#[derive(Serialize)]
pub struct LocationFilters {
    /// Cut to [`crate::list::MAX_SEARCH_CHARS`] by [`search_term`], never dropped.
    search: Option<String>,
    warehouse: Option<i64>,
    /// Absent: active only.
    #[validate(one_of("active", "archived", "all"))]
    status: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    per_page: Option<u64>,
}

#[laravel::query]
pub struct NewLocationQuery {
    warehouse: Option<i64>,
}

/// A row of the list (`LocationRow` in `types/locations.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocationRow {
    id: i64,
    name: String,
    full_name: String,
    warehouse_id: i64,
    active: bool,
    is_main: bool,
    /// Products with stock on hand here; only with `stock-levels:view`.
    #[serde(skip_serializing_if = "Option::is_none")]
    product_count: Option<i64>,
    group_key: String,
}

/// A warehouse in the list's summary and the location form's select (`WarehouseOption`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct WarehouseOption {
    pub id: i64,
    pub name: String,
    pub code: String,
    pub active: bool,
    pub location_count: i64,
}

/// A location's page (`LocationDetail`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocationDetail {
    id: i64,
    name: String,
    full_name: String,
    warehouse_id: i64,
    warehouse_name: String,
    warehouse_active: bool,
    active: bool,
    is_main: bool,
    /// Stock levels or moves point at it: it can't be deleted or moved to another warehouse.
    used: bool,
    /// Products with stock on hand here; only with `stock-levels:view`.
    #[serde(skip_serializing_if = "Option::is_none")]
    product_count: Option<i64>,
    /// Why it can't be archived now, or None.
    archive_blocker: Option<String>,
}

pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<LocationFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsView))
        .await?;

    let active = active_filter(filters.status.as_deref());
    let filtered = Location::query()
        .filter(Location::company_id.eq(company.id))
        .when_some(active, |q, active| q.filter(Location::active.eq(active)))
        .when_some(filters.warehouse, |q, id| q.filter(Location::warehouse_id.eq(id)))
        .when_some(search_term(filters.search.as_deref()), |q, term| {
            q.filter(full_name().contains(term))
        });
    // Always grouped by warehouse: the main warehouse (made first) leads, its main location first.
    let page = filtered
        .clone()
        .order_by(Location::warehouse_id)
        .order_by(Location::is_main.desc())
        .order_by(Location::name)
        .order_by(Location::id)
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1);

    let counts: Vec<GroupCount<i64>> = filtered
        .select_column(Location::warehouse_id)
        .select((
            Location::warehouse_id.expr().alias("key"),
            col("*").count().alias("count"),
        ))
        .group_by([Location::warehouse_id])
        .get()
        .await?;
    let counts: HashMap<String, i64> = counts
        .into_iter()
        .map(|row| (group_key(Some(row.key)), row.count))
        .collect();

    // All of them, archived too: an active warehouse can hold archived locations.
    let warehouses = warehouses_of(&company, None).await?;
    let labels: HashMap<String, String> = warehouses
        .iter()
        .map(|warehouse| {
            (
                warehouse.id.to_string(),
                format!("{} ({})", warehouse.name, warehouse.code),
            )
        })
        .collect();
    let groups = headers(
        page.items()
            .iter()
            .map(|location| group_key(Some(location.warehouse_id))),
        &counts,
        |key| labels.get(key).cloned().unwrap_or_default(),
    );

    let names = Location::names_of(page.items()).await?;
    let ids: Vec<i64> = page.items().iter().map(|location| location.id).collect();
    let product_counts = if sees_stock(&user, &company).await? {
        Some(product_counts(&ids).await?)
    } else {
        None
    };
    let locations = page
        .appends(&filters)
        .with_path(format!("/{}/locations", company.code))
        .map(|location| LocationRow {
            full_name: names.get(&location.id).cloned().unwrap_or_default(),
            product_count: product_counts
                .as_ref()
                .map(|counts| counts.get(&location.id).copied().unwrap_or(0)),
            group_key: group_key(Some(location.warehouse_id)),
            id: location.id,
            name: location.name,
            warehouse_id: location.warehouse_id,
            active: location.active,
            is_main: location.is_main,
        });

    Ok(inertia::render(
        "locations/Index",
        props! {
            "company" => company,
            "locations" => locations,
            "groups" => groups,
            "warehouses" => warehouses,
            "filters" => filters,
        },
    ))
}

pub async fn create(
    user: Authenticated<User>,
    company: Company,
    Query(query): Query<NewLocationQuery>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsCreate))
        .await?;

    let warehouses = warehouses_of(&company, Some(true)).await?;
    let chosen = query
        .warehouse
        .filter(|id| warehouses.iter().any(|warehouse| warehouse.id == *id));

    Ok(inertia::render(
        "locations/Form",
        props! {
            "company" => company,
            "location" => None::<LocationDetail>,
            "warehouses" => warehouses,
            "warehouseId" => chosen,
        },
    ))
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<LocationForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsCreate))
        .await?;
    ensure_company_warehouse(&company, form.warehouse_id).await?;
    ensure_unique_name(&form, None).await?;

    let saved = audit::transaction(async || {
        lock_active_warehouse(&company, form.warehouse_id).await?;
        create!(Location {
            company_id: company.id,
            warehouse_id: form.warehouse_id,
            name: &form.name,
        })
        .await
    })
    .await;
    let location = explain_unique_violation(saved, async || ensure_unique_name(&form, None).await).await?;

    inertia::flash("toast", format!("Location {} created.", location.display_name().await?))?;

    Ok(Redirect::to(format!("/{}/locations/{}", company.code, location.id)))
}

pub async fn edit(user: Authenticated<User>, company: Company, location: Location) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsView))
        .await?;

    let warehouse = Warehouse::find_or_fail(location.warehouse_id).await?;
    let warehouses: Vec<WarehouseOption> = warehouses_of(&company, None)
        .await?
        .into_iter()
        .filter(|option| option.active || option.id == location.warehouse_id)
        .collect();
    let detail = LocationDetail {
        full_name: location.full_name(&warehouse.code),
        warehouse_name: warehouse.name,
        warehouse_active: warehouse.active,
        used: is_used(location.id).await?,
        product_count: if sees_stock(&user, &company).await? {
            Some(
                product_counts(&[location.id])
                    .await?
                    .get(&location.id)
                    .copied()
                    .unwrap_or(0),
            )
        } else {
            None
        },
        archive_blocker: archive_blocker(&location).await?,
        id: location.id,
        name: location.name.clone(),
        warehouse_id: location.warehouse_id,
        active: location.active,
        is_main: location.is_main,
    };
    let (company_id, location_id) = (company.id, location.id);

    Ok(inertia::render(
        "locations/Form",
        props! {
            "history" => inertia::defer(async move || audit::history(company_id, "location", location_id).await).rescue(),
            "company" => company,
            "location" => Some(detail),
            "warehouses" => warehouses,
            "warehouseId" => Some(location.warehouse_id),
        },
    ))
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    location: Location,
    Valid(form): Valid<LocationForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsEdit))
        .await?;
    let location_id = location.id;
    ensure_company_warehouse(&company, form.warehouse_id).await?;
    ensure_unique_name(&form, Some(location_id)).await?;

    let saved = save(&company, &location, &form.name, form.warehouse_id).await;
    let location = explain_unique_violation(saved, async || ensure_unique_name(&form, Some(location_id)).await).await?;

    inertia::flash("toast", format!("Location {} saved.", location.display_name().await?))?;

    Ok(Redirect::back())
}

/// Renames `loaded` (the row as the request found it) and moves it to `warehouse_id`, with every
/// check on the locked row; the target warehouse is locked before the location (the lock order).
/// A location moved to another warehouse by another save after this request loaded it is refused;
/// otherwise the last save wins, as on every other form.
pub async fn save(company: &Company, loaded: &Location, name: &str, warehouse_id: i64) -> laravel::Result<Location> {
    audit::transaction(async || {
        if warehouse_id != loaded.warehouse_id {
            lock_active_warehouse(company, warehouse_id).await?;
        }
        let mut location = lock(loaded.id).await?;
        if location.warehouse_id != loaded.warehouse_id {
            invalid!(location => "This location just changed; reload and try again.");
        }
        let moving = warehouse_id != location.warehouse_id;
        if moving && location.is_main {
            invalid!(warehouse_id => "The main location stays in the main warehouse.");
        }
        if moving && is_used(location.id).await? {
            invalid!(warehouse_id => "Stock has been kept here, so it stays in its warehouse. Add a new location instead.");
        }
        update!(location {
            warehouse_id: warehouse_id,
            name: name,
        })
        .await?;
        Ok(location)
    })
    .await
}

pub async fn destroy(user: Authenticated<User>, company: Company, location: Location) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsDelete))
        .await?;

    let name = location.display_name().await?;
    audit::transaction(async || {
        let location = lock(location.id).await?;
        if location.is_main {
            invalid!(location => "The main location can't be deleted.");
        }
        if is_used(location.id).await? {
            invalid!(location => "Stock has been kept here, so it can't be deleted. Archive it instead.");
        }
        location.delete().await
    })
    .await?;

    inertia::flash("toast", format!("Location {name} deleted."))?;

    Ok(Redirect::to(format!("/{}/locations", company.code)))
}

/// The location row, locked `FOR UPDATE`: a stock move in flight (which holds it `FOR SHARE`)
/// commits first, so the checks after this see its stock.
pub(super) async fn lock(location_id: i64) -> laravel::Result<Location> {
    Location::query()
        .filter(Location::id.eq(location_id))
        .lock_for_update()
        .first_or_fail()
        .await
}

/// Locks the company's warehouse `FOR SHARE`, refusing one of another company or archived, so it
/// can't be archived while a location is added to it.
pub(super) async fn lock_active_warehouse(company: &Company, warehouse_id: i64) -> laravel::Result<Warehouse> {
    let warehouse = Warehouse::query()
        .filter(Warehouse::company_id.eq(company.id) & Warehouse::id.eq(warehouse_id))
        .shared_lock()
        .first()
        .await?;
    match warehouse {
        None => invalid!(warehouse_id => "Pick a warehouse of this company."),
        Some(warehouse) if !warehouse.active => {
            invalid!(warehouse_id => format!("{} is archived.", warehouse.name))
        }
        Some(warehouse) => Ok(warehouse),
    }
}

/// A location's full name in SQL, "WH/Shelf A", so a search finds "WH/Sh" and a warehouse code.
fn full_name() -> Expr {
    Expr::from(db::raw!(
        "((select warehouses.code from warehouses where warehouses.id = locations.warehouse_id) || '/' || locations.name)"
    ))
}

/// `Some(true)` for active only (the default), `Some(false)` for archived only, None for all.
fn active_filter(status: Option<&str>) -> Option<bool> {
    match status {
        Some("all") => None,
        Some("archived") => Some(false),
        _ => Some(true),
    }
}

/// The company's warehouses (active, archived or all), oldest first, with their location counts.
pub(super) async fn warehouses_of(company: &Company, active: Option<bool>) -> laravel::Result<Vec<WarehouseOption>> {
    let warehouses = Warehouse::query()
        .filter(Warehouse::company_id.eq(company.id))
        .when_some(active, |q, active| q.filter(Warehouse::active.eq(active)))
        .order_by(Warehouse::id)
        .get()
        .await?;
    let counts: Vec<GroupCount<i64>> = Location::query()
        .filter(Location::company_id.eq(company.id))
        .select_column(Location::warehouse_id)
        .select((
            Location::warehouse_id.expr().alias("key"),
            col("*").count().alias("count"),
        ))
        .group_by([Location::warehouse_id])
        .get()
        .await?;
    let counts: HashMap<i64, i64> = counts.into_iter().map(|row| (row.key, row.count)).collect();

    Ok(warehouses
        .into_iter()
        .map(|warehouse| WarehouseOption {
            location_count: counts.get(&warehouse.id).copied().unwrap_or(0),
            id: warehouse.id,
            name: warehouse.name,
            code: warehouse.code,
            active: warehouse.active,
        })
        .collect())
}

/// How much a location holds is stock-level data: shown only with `stock-levels:view`.
async fn sees_stock(user: &User, company: &Company) -> laravel::Result<bool> {
    user.can(CompanyPolicy::allows, (company, &Permission::StockLevelsView))
        .await
}

/// How many products each location holds on hand.
async fn product_counts(location_ids: &[i64]) -> laravel::Result<HashMap<i64, i64>> {
    if location_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let counts: Vec<GroupCount<i64>> = StockLevel::query()
        .filter(StockLevel::location_id.is_in(location_ids.to_vec()) & StockLevel::quantity.gt(Decimal::default()))
        .select_column(StockLevel::location_id)
        .select((
            StockLevel::location_id.expr().alias("key"),
            col("*").count().alias("count"),
        ))
        .group_by([StockLevel::location_id])
        .get()
        .await?;
    Ok(counts.into_iter().map(|row| (row.key, row.count)).collect())
}

/// A location is used once a stock level, a move (at either end) or a receipt points at it. A
/// receipt of Services only makes no move, and its row still holds the location.
pub(super) async fn is_used(location_id: i64) -> laravel::Result<bool> {
    if StockLevel::query()
        .filter(StockLevel::location_id.eq(location_id))
        .exists()
        .await?
    {
        return Ok(true);
    }
    if Receipt::query()
        .filter(Receipt::location_id.eq(location_id))
        .exists()
        .await?
    {
        return Ok(true);
    }
    StockMove::query()
        .filter(StockMove::from_location_id.eq(location_id) | StockMove::to_location_id.eq(location_id))
        .exists()
        .await
}

/// Why the location can't be archived: the main location never, one holding or reserving stock
/// not until it's emptied.
pub(super) async fn archive_blocker(location: &Location) -> laravel::Result<Option<String>> {
    if location.is_main {
        return Ok(Some(
            "The main location can't be archived: sales orders take stock from it.".to_owned(),
        ));
    }
    let zero = Decimal::default();
    let holds_stock = StockLevel::query()
        .filter(
            StockLevel::location_id.eq(location.id)
                & (StockLevel::quantity.gt(zero.clone()) | StockLevel::reserved.gt(zero)),
        )
        .exists()
        .await?;
    Ok(holds_stock.then(|| "It holds or reserves stock. Move the stock out first.".to_owned()))
}

/// Checked before the name, so a clash never tells about another company's warehouse.
async fn ensure_company_warehouse(company: &Company, warehouse_id: i64) -> laravel::Result<()> {
    let found = Warehouse::query()
        .filter(Warehouse::company_id.eq(company.id) & Warehouse::id.eq(warehouse_id))
        .exists()
        .await?;
    if !found {
        invalid!(warehouse_id => "Pick a warehouse of this company.");
    }
    Ok(())
}

/// Names are unique in their warehouse, ignoring case; the unique index is the last guard.
async fn ensure_unique_name(form: &LocationForm, except: Option<i64>) -> laravel::Result<()> {
    let name = form.name.as_str();
    let taken = Location::query()
        .filter(Location::warehouse_id.eq(form.warehouse_id))
        .filter(db::raw!("lower(name) = lower({name})"))
        .filter(Location::id.ne(except.unwrap_or(0)))
        .exists()
        .await?;
    if taken {
        invalid!(name => "Another location in this warehouse already has this name.");
    }
    Ok(())
}
