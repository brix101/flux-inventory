use std::collections::{BTreeMap, HashMap};

use laravel::auth::Authenticated;
use laravel::db::{self, Expr, col};
use laravel::inertia::{self, Page, props};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use serde::Serialize;

use crate::access::Permission;
use crate::list::{GroupCount, GroupHeader, headers, page_size, search_term};
use crate::models::{
    AdjustmentReason, Category, Company, CompanyPolicy, CompanyProduct, Location, Product, StockLevel, Unit, User,
    Warehouse,
};
use crate::money::round_half_up;

#[laravel::query]
#[derive(Serialize)]
pub struct StockFilters {
    /// Cut to [`crate::list::MAX_SEARCH_CHARS`] by [`search_term`], never dropped.
    search: Option<String>,
    product: Option<i64>,
    warehouse: Option<i64>,
    location: Option<i64>,
    category: Option<i64>,
    /// `1` also lists rows with nothing on hand and nothing reserved.
    #[validate(one_of("1"))]
    empty: Option<String>,
    #[validate(one_of("location", "product"))]
    group_by: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    per_page: Option<u64>,
}

/// A row of the Stock list (`StockRow` in `types/stock.ts`): one product at one location, in the
/// product's stock unit.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StockRow {
    id: i64,
    pub(crate) product_id: i64,
    pub(crate) product: String,
    pub(crate) sku: String,
    pub(crate) location_id: i64,
    pub(crate) location: String,
    pub(crate) on_hand: Decimal,
    pub(crate) reserved: Decimal,
    pub(crate) available: Decimal,
    pub(crate) unit: String,
    /// On hand × this company's average cost, rounded half up to centavos; only for people who
    /// see costs (`products:edit`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) value: Option<Decimal>,
    /// The row's group when the list is grouped: its location or product id.
    #[serde(skip_serializing_if = "Option::is_none")]
    group_key: Option<String>,
}

#[derive(Serialize)]
struct SelectOption {
    value: String,
    label: String,
}

/// One of this company's locations (`StockLocation`); the dialogs offer only the active ones.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocationOption {
    id: i64,
    name: String,
    is_main: bool,
    active: bool,
}

/// A unit Receive offers (`StockUnit`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UnitOption {
    id: i64,
    name: String,
    unit_category_id: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Abilities {
    /// A manual receipt, without a purchase order: `stock-movements:adjust`, like Adjust.
    receive: bool,
    adjust: bool,
    transfer: bool,
    /// Typing a receipt's unit price, as for the average cost.
    set_cost: bool,
}

/// Stock: a row per product and location (`stock-levels:view`), with the Receive, Adjust and
/// Transfer dialogs for those allowed.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<StockFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::StockLevelsView))
        .await?;

    let show_value = shows_cost(&user, &company).await?;
    let list = query(&company, &filters).await?;
    let page = list
        .ordered
        .clone()
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1);
    let rows = Rows::load(&company, list.grouping, page.items(), show_value).await?;

    let page_keys: Vec<String> = page
        .items()
        .iter()
        .filter_map(|level| list.grouping.key_of(level))
        .collect();
    let groups = group_headers(&list, page_keys, &rows).await?;

    let levels = page
        .appends(&filters)
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/stock", company.code))
        .map(|level| rows.row(level));

    let may_adjust = user
        .can(CompanyPolicy::allows, (&company, &Permission::StockMovementsAdjust))
        .await?;
    let can = Abilities {
        receive: may_adjust,
        adjust: may_adjust,
        transfer: user
            .can(CompanyPolicy::allows, (&company, &Permission::StockMovementsTransfer))
            .await?,
        set_cost: show_value,
    };
    let warehouses = Warehouse::query()
        .filter(Warehouse::company_id.eq(company.id))
        .order_by(Warehouse::code)
        .get()
        .await?;
    let paths = Category::category_paths().await?;
    let product_filter = product_filter(filters.product).await?;

    Ok(inertia::render(
        "stock/Index",
        props! {
            "levels" => levels,
            "groups" => groups,
            "filters" => filters,
            "productFilter" => product_filter,
            "warehouses" => warehouses
                .into_iter()
                .map(|warehouse| SelectOption { value: warehouse.id.to_string(), label: warehouse.name })
                .collect::<Vec<_>>(),
            "locations" => location_options(&company).await?,
            "categories" => category_options(&paths),
            "units" => unit_options().await?,
            "reasons" => AdjustmentReason::ALL
                .into_iter()
                .map(|reason| SelectOption { value: reason.key().to_owned(), label: reason.label().to_owned() })
                .collect::<Vec<_>>(),
            "can" => can,
            "company" => company,
        },
    ))
}

/// Whether the viewer sees costs and stock value: only with `products:edit`, as on the product
/// page.
pub(crate) async fn shows_cost(user: &User, company: &Company) -> laravel::Result<bool> {
    user.can(CompanyPolicy::allows, (company, &Permission::ProductsEdit))
        .await
}

/// The list's Group by, from its `group_by` (anything else was dropped by the query struct).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grouping {
    None,
    Location,
    Product,
}

impl Grouping {
    fn key_of(self, level: &StockLevel) -> Option<String> {
        match self {
            Grouping::Location => Some(level.location_id.to_string()),
            Grouping::Product => Some(level.product_id.to_string()),
            Grouping::None => None,
        }
    }
}

/// The stock levels of the list: its search and filters, in page order.
pub(crate) struct StockList {
    /// Filtered, not ordered: the Group by counts start from it.
    filtered: db::Builder<StockLevel>,
    /// Filtered and in page order: by product then location, or by location first when grouped
    /// by location.
    pub(crate) ordered: db::Builder<StockLevel>,
    pub(crate) grouping: Grouping,
}

/// The list's stock levels in page order: the Stock page pages through it and its export reads it
/// whole. Only this company's levels.
pub(crate) async fn query(company: &Company, filters: &StockFilters) -> laravel::Result<StockList> {
    let company_id = company.id;
    let zero = Decimal::default();
    let categories = match filters.category {
        Some(id) => Some(Category::descendant_ids(id).await?),
        None => None,
    };
    let products_matching = |condition: db::Condition| {
        StockLevel::product_id.is_in(Product::query().filter(condition).select_column(Product::id))
    };

    let filtered = StockLevel::query()
        .filter(StockLevel::company_id.eq(company_id))
        .when(filters.empty.is_none(), |q| {
            q.filter(StockLevel::quantity.gt(zero.clone()) | StockLevel::reserved.gt(zero.clone()))
        })
        .when_some(filters.product, |q, id| q.filter(StockLevel::product_id.eq(id)))
        .when_some(filters.location, |q, id| q.filter(StockLevel::location_id.eq(id)))
        .when_some(filters.warehouse, |q, id| {
            q.filter(
                StockLevel::location_id.is_in(
                    Location::query()
                        .filter(Location::company_id.eq(company_id) & Location::warehouse_id.eq(id))
                        .select_column(Location::id),
                ),
            )
        })
        .when_some(search_term(filters.search.as_deref()), |q, term| {
            q.filter(products_matching(
                Product::name.contains(term) | Product::sku.contains(term),
            ))
        })
        .when_some(categories, |q, ids| {
            q.filter(products_matching(Product::category_id.is_in(ids)))
        });

    let product_name = Expr::from(db::raw!(
        "(select p.name from products p where p.id = stock_levels.product_id)"
    ));
    let location_name = Expr::from(db::raw!(
        "(select w.code || '/' || l.name from locations l join warehouses w on w.id = l.warehouse_id \
         where l.id = stock_levels.location_id)"
    ));
    let grouping = match filters.group_by.as_deref() {
        Some("location") => Grouping::Location,
        Some("product") => Grouping::Product,
        _ => Grouping::None,
    };
    let by_product = |q: db::Builder<StockLevel>| q.order_by(product_name.clone()).order_by(StockLevel::product_id);
    let by_location = |q: db::Builder<StockLevel>| q.order_by(location_name.clone()).order_by(StockLevel::location_id);
    let ordered = match grouping {
        Grouping::Location => by_product(by_location(filtered.clone())),
        Grouping::Product | Grouping::None => by_location(by_product(filtered.clone())),
    };

    Ok(StockList {
        filtered,
        ordered: ordered.order_by(StockLevel::id),
        grouping,
    })
}

/// What the rows need besides the levels: product names, unit names, location names and, for
/// people who see costs, this company's average costs.
pub(crate) struct Rows {
    grouping: Grouping,
    products: HashMap<i64, Product>,
    units: HashMap<i64, String>,
    locations: HashMap<i64, String>,
    /// None when the viewer may not see costs.
    costs: Option<HashMap<i64, Decimal>>,
}

impl Rows {
    pub(crate) async fn load(
        company: &Company,
        grouping: Grouping,
        levels: &[StockLevel],
        show_value: bool,
    ) -> laravel::Result<Self> {
        let ids: Vec<i64> = levels.iter().map(|level| level.product_id).collect();
        let products = Product::query()
            .filter(Product::id.is_in(&ids))
            .get()
            .await?
            .into_iter()
            .map(|product| (product.id, product))
            .collect();
        let units = Unit::query()
            .get()
            .await?
            .into_iter()
            .map(|unit| (unit.id, unit.name))
            .collect();
        let costs = if show_value {
            Some(
                CompanyProduct::query()
                    .filter(CompanyProduct::company_id.eq(company.id) & CompanyProduct::product_id.is_in(&ids))
                    .get()
                    .await?
                    .into_iter()
                    .map(|row| (row.product_id, row.average_cost))
                    .collect(),
            )
        } else {
            None
        };
        Ok(Rows {
            grouping,
            products,
            units,
            locations: Location::full_names(company.id).await?,
            costs,
        })
    }

    pub(crate) fn row(&self, level: StockLevel) -> StockRow {
        let product = self.products.get(&level.product_id);
        let value = self.costs.as_ref().map(|costs| {
            let cost = costs.get(&level.product_id).cloned().unwrap_or_default();
            round_half_up(&(&level.quantity * &cost), 2)
        });
        StockRow {
            group_key: self.grouping.key_of(&level),
            product: product.map(|product| product.name.clone()).unwrap_or_default(),
            sku: product.map(|product| product.sku.clone()).unwrap_or_default(),
            unit: product
                .and_then(|product| self.units.get(&product.stock_unit_id).cloned())
                .unwrap_or_default(),
            location: self.locations.get(&level.location_id).cloned().unwrap_or_default(),
            available: level.available().with_scale(3),
            on_hand: level.quantity.with_scale(3),
            reserved: level.reserved.with_scale(3),
            value,
            id: level.id,
            product_id: level.product_id,
            location_id: level.location_id,
        }
    }

    fn label(&self, key: &str) -> String {
        let Ok(id) = key.parse::<i64>() else {
            return key.to_owned();
        };
        match self.grouping {
            Grouping::Location => self.locations.get(&id).cloned(),
            Grouping::Product => self.products.get(&id).map(|product| product.name.clone()),
            Grouping::None => None,
        }
        .unwrap_or_else(|| format!("#{id}"))
    }
}

/// The Group by headers for this page, counted on the same filters across every page (only the
/// groups on this page are counted).
async fn group_headers(list: &StockList, page_keys: Vec<String>, rows: &Rows) -> laravel::Result<Vec<GroupHeader>> {
    let column = match list.grouping {
        Grouping::Location => StockLevel::location_id,
        Grouping::Product => StockLevel::product_id,
        Grouping::None => return Ok(Vec::new()),
    };
    let page_ids: Vec<i64> = page_keys.iter().filter_map(|key| key.parse().ok()).collect();
    let counts: Vec<GroupCount<i64>> = list
        .filtered
        .clone()
        .filter(column.is_in(page_ids))
        .select_column(column)
        .select((column.expr().alias("key"), col("*").count().alias("count")))
        .group_by([column])
        .get()
        .await?;
    let counts = counts.into_iter().map(|row| (row.key.to_string(), row.count)).collect();
    Ok(headers(page_keys, &counts, |key| rows.label(key)))
}

/// The product of `?product=` (from the product page's On hand button), so its filter chip shows
/// its name.
async fn product_filter(product: Option<i64>) -> laravel::Result<Option<SelectOption>> {
    let Some(id) = product else { return Ok(None) };
    let product = Product::query().filter(Product::id.eq(id)).first().await?;
    Ok(Some(SelectOption {
        value: id.to_string(),
        label: product.map_or_else(|| format!("#{id}"), |product| product.name),
    }))
}

/// This company's locations, active first, by name: the filters list them all, the dialogs only
/// the active ones.
async fn location_options(company: &Company) -> laravel::Result<Vec<LocationOption>> {
    let locations = Location::query()
        .filter(Location::company_id.eq(company.id))
        .get()
        .await?;
    let mut names = Location::names_of(&locations).await?;
    let mut options: Vec<LocationOption> = locations
        .into_iter()
        .map(|location| LocationOption {
            name: names.remove(&location.id).unwrap_or_default(),
            id: location.id,
            is_main: location.is_main,
            active: location.active,
        })
        .collect();
    options.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.name.cmp(&b.name)));
    Ok(options)
}

fn category_options(paths: &BTreeMap<i64, String>) -> Vec<SelectOption> {
    let mut options: Vec<SelectOption> = paths
        .iter()
        .map(|(id, path)| SelectOption {
            value: id.to_string(),
            label: path.clone(),
        })
        .collect();
    options.sort_by_key(|option| option.label.to_lowercase());
    options
}

async fn unit_options() -> laravel::Result<Vec<UnitOption>> {
    Ok(Unit::query()
        .order_by(Unit::name)
        .get()
        .await?
        .into_iter()
        .map(|unit| UnitOption {
            id: unit.id,
            name: unit.name,
            unit_category_id: unit.unit_category_id,
        })
        .collect())
}

/// The list's filters in words, for the export's history entry: `Search "bolt"; Location
/// WH/Shelf A; Include empty; grouped by Location`, or `No filters`.
pub(crate) async fn describe(company: &Company, filters: &StockFilters) -> laravel::Result<String> {
    let mut parts = Vec::new();
    if let Some(term) = search_term(filters.search.as_deref()) {
        parts.push(format!("Search \"{term}\""));
    }
    if let Some(product) = product_filter(filters.product).await? {
        parts.push(format!("Product {}", product.label));
    }
    if let Some(id) = filters.warehouse {
        let warehouse = Warehouse::query()
            .filter(Warehouse::company_id.eq(company.id) & Warehouse::id.eq(id))
            .first()
            .await?;
        parts.push(format!(
            "Warehouse {}",
            warehouse.map_or_else(|| format!("#{id}"), |warehouse| warehouse.name)
        ));
    }
    if let Some(id) = filters.location {
        let name = Location::full_names(company.id).await?.remove(&id);
        parts.push(format!("Location {}", name.unwrap_or_else(|| format!("#{id}"))));
    }
    if let Some(id) = filters.category {
        let path = Category::category_paths().await?.remove(&id);
        parts.push(format!("Category {}", path.unwrap_or_else(|| format!("#{id}"))));
    }
    if filters.empty.is_some() {
        parts.push("Include empty".to_owned());
    }
    match filters.group_by.as_deref() {
        Some("location") => parts.push("grouped by Location".to_owned()),
        Some("product") => parts.push("grouped by Product".to_owned()),
        _ => {}
    }
    Ok(if parts.is_empty() {
        "No filters".to_owned()
    } else {
        parts.join("; ")
    })
}
