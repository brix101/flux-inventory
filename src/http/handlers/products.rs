use std::collections::{BTreeMap, HashMap};

use laravel::auth::Authenticated;
use laravel::db::{self, Expr, IntoExpr, col};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Sometimes, ValidRequest, invalid};
use serde::Serialize;

use crate::access::Permission;
use crate::audit;
use crate::export::MAX_ROWS;
use crate::http::handlers::{stock_levels, supplier_prices};
use crate::list::{self, GroupCount, GroupHeader, group_key, headers, page_size, search_term};
use crate::models::{
    Category, Company, CompanyName, CompanyPolicy, CompanyProduct, ImageSize, PriceSource, Product, ProductType,
    StockMove, SupplierPrice, Unit, UnitCategory, User,
};
use crate::money::round_half_up;
use crate::notes;
use crate::numbering;
use crate::purchasing;
use crate::records::{RecordType, Target};
use crate::requisitions;
use crate::stock;
use crate::unique::explain_unique_violation;

/// The product's shared details. No SKU: it is read-only, generated when the product is created
/// (`store`) and never changed through the app, so a `sku` sent with either is ignored.
#[laravel::input]
#[validate(authenticated)]
pub struct ProductForm {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(
        max_length(64),
        regex(r"\A[A-Za-z0-9]+\z").message("The barcode may only contain letters and digits.")
    )]
    barcode: Option<String>,
    #[validate(exists(Category::id))]
    category_id: Option<i64>,
    #[validate(required)]
    product_type: ProductType,
    #[validate(required, exists(UnitCategory::id), label = "unit category")]
    unit_category_id: i64,
    #[validate(required, exists(Unit::id), label = "stock unit")]
    stock_unit_id: i64,
    #[validate(required, exists(Unit::id), label = "purchase unit")]
    purchase_unit_id: i64,
    #[validate(max_length(5000))]
    description: Option<String>,
    /// The shared sale price, per stock unit, in the editing company's currency.
    #[validate(decimal(0, 4), min_value(0), max_value(9999999999), label = "sale price")]
    sale_price: Option<Decimal>,
    /// The shared price the page loaded. A posted price equal to it was left alone, so the stored
    /// price and its currency stay: another company may have changed them since the page opened.
    /// Left out, the stored price stands in for it.
    sale_price_loaded: Sometimes<Option<Decimal>>,
}

/// The owner select, read only from a super admin: from anyone else the field is never decoded,
/// so whatever it holds can't fail their save.
#[laravel::input]
#[validate(authenticated)]
pub struct OwnerChange {
    #[validate(label = "owner")]
    owner_company_id: Option<i64>,
}

#[laravel::query]
#[derive(Serialize)]
pub struct ProductFilters {
    /// Cut to [`crate::list::MAX_SEARCH_CHARS`] by [`search_term`], never dropped.
    search: Option<String>,
    category: Option<i64>,
    #[serde(rename = "type")]
    product_type: Option<ProductType>,
    #[validate(one_of("active", "hidden", "archived", "all"))]
    status: Option<String>,
    #[validate(one_of("name", "-name", "sku", "-sku", "price", "-price"))]
    sort: Option<String>,
    #[validate(one_of("category", "type"))]
    group_by: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    per_page: Option<u64>,
}

/// A row of the products list (`ProductRow` in `types/catalog.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProductRow {
    id: i64,
    pub(crate) name: String,
    pub(crate) sku: String,
    pub(crate) barcode: Option<String>,
    pub(crate) category_path: Option<String>,
    #[serde(rename = "type")]
    pub(crate) product_type: ProductType,
    pub(crate) stock_unit: String,
    /// The price used here: this company's own, else the shared one in this company's currency.
    #[serde(serialize_with = "serialize_price")]
    pub(crate) sale_price: Option<Decimal>,
    pub(crate) price_source: Option<PriceSource>,
    pub(crate) status: ProductStatus,
    /// The owning company's name.
    pub(crate) owner: String,
    /// This company's reorder level, or `None` when it has none set here.
    pub(crate) reorder_level: Option<Decimal>,
    /// This company's average cost (0.0000 without settings here), only for those with
    /// `products:edit`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) average_cost: Option<Decimal>,
    /// The 96 px image, or `None` for the placeholder.
    image_url: Option<String>,
    /// The row's group when the list is grouped (`"none"` for no category).
    #[serde(skip_serializing_if = "Option::is_none")]
    group_key: Option<String>,
}

/// A product's status here: archived for every company, hidden in this one, or active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ProductStatus {
    Active,
    Hidden,
    Archived,
}

impl ProductStatus {
    pub(crate) fn label(self) -> &'static str {
        match self {
            ProductStatus::Active => "Active",
            ProductStatus::Hidden => "Hidden",
            ProductStatus::Archived => "Archived",
        }
    }
}

fn serialize_price<S: serde::Serializer>(price: &Option<Decimal>, serializer: S) -> Result<S::Ok, S::Error> {
    price.as_ref().map(price_text).serialize(serializer)
}

/// The new-product form's query: `from` is the product to duplicate. A value that isn't an id
/// is dropped, which gives the blank form.
#[laravel::query]
pub struct NewProduct {
    from: Option<i64>,
}

/// What Duplicate copies into the new-product form (`ProductCopy`): the shared details only. Never
/// the SKU, barcode or image, nor any company's own settings; the shared price only where it is
/// the one used here (in this company's currency).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProductCopy {
    name: String,
    #[serde(rename = "type")]
    product_type: ProductType,
    category_id: Option<i64>,
    unit_category_id: i64,
    stock_unit_id: i64,
    purchase_unit_id: i64,
    description: Option<String>,
    sale_price: Option<String>,
}

impl ProductCopy {
    const SUFFIX: &str = " (copy)";
    /// The name's `max_length` in [`ProductForm`], so the copy can be created as it is.
    const NAME_MAX_CHARS: usize = 255;

    fn new(product: &Product, company: &Company) -> Self {
        let room = Self::NAME_MAX_CHARS - Self::SUFFIX.chars().count();
        let name: String = product.name.chars().take(room).collect();
        let same_currency = product.price_currency.as_deref() == Some(company.currency.as_str());

        ProductCopy {
            name: format!("{}{}", name.trim_end(), Self::SUFFIX),
            product_type: product.product_type,
            category_id: product.category_id,
            unit_category_id: product.unit_category_id,
            stock_unit_id: product.stock_unit_id,
            purchase_unit_id: product.purchase_unit_id,
            description: product.description.clone(),
            sale_price: product.sale_price.as_ref().filter(|_| same_currency).map(price_text),
        }
    }
}

/// The fields every company shares (`ProductDetail`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProductDetail {
    id: i64,
    name: String,
    sku: String,
    barcode: Option<String>,
    category_id: Option<i64>,
    #[serde(rename = "type")]
    product_type: ProductType,
    stock_unit_id: i64,
    purchase_unit_id: i64,
    description: Option<String>,
    active: bool,
    owner_company: CompanyName,
    sale_price: Option<String>,
    price_currency: Option<String>,
    /// The other active companies with settings for it, for the "also uses this product" warning.
    used_by: Vec<CompanyName>,
    /// The 512 px image, or `None` for the placeholder.
    image_url: Option<String>,
    /// An upload is still being optimized.
    image_pending: bool,
}

impl ProductDetail {
    async fn load(product: &Product, company: &Company) -> laravel::Result<Self> {
        let image_url = product.image_url(&company.code, ImageSize::Large);
        let owner = Company::find_or_fail(product.owner_company_id).await?;
        let mut others: Vec<i64> = CompanyProduct::query()
            .filter(CompanyProduct::product_id.eq(product.id) & CompanyProduct::company_id.ne(company.id))
            .pluck(CompanyProduct::company_id)
            .await?;
        others.extend(purchasing::companies_ordering_product(product.id, company.id).await?);
        others.extend(requisitions::companies_requesting_product(product.id, company.id).await?);
        let used_by = Company::query()
            .filter(Company::id.is_in(others) & Company::is_active.eq(true))
            .order_by(Company::name)
            .get()
            .await?;

        Ok(ProductDetail {
            id: product.id,
            name: product.name.clone(),
            sku: product.sku.clone(),
            barcode: product.barcode.clone(),
            category_id: product.category_id,
            product_type: product.product_type,
            stock_unit_id: product.stock_unit_id,
            purchase_unit_id: product.purchase_unit_id,
            description: product.description.clone(),
            active: product.active,
            owner_company: owner.into(),
            sale_price: product.sale_price.as_ref().map(price_text),
            price_currency: product.price_currency.clone(),
            used_by: used_by.into_iter().map(CompanyName::from).collect(),
            image_url,
            image_pending: product.image_pending_version.is_some(),
        })
    }
}

/// This company's settings for the product, or the defaults without a row (`CompanySettings`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompanySettings {
    active: bool,
    /// Left out for people without `products:edit` here.
    #[serde(skip_serializing_if = "Option::is_none")]
    average_cost: Option<String>,
    sale_price: Option<String>,
    reorder_level: Option<String>,
    purchase_unit_id: Option<i64>,
    /// The company has stock moves of the product, so only moves change its average cost. Always
    /// false for people who don't see the cost.
    average_cost_locked: bool,
}

impl CompanySettings {
    fn new(row: Option<&CompanyProduct>, show_cost: bool, average_cost_locked: bool) -> Self {
        let cost = |cost: &Decimal| show_cost.then(|| cost.with_scale(4).to_string());
        match row {
            Some(row) => CompanySettings {
                active: row.active,
                average_cost: cost(&row.average_cost),
                sale_price: row.sale_price.as_ref().map(price_text),
                reorder_level: row.reorder_level.as_ref().map(|level| level.with_scale(3).to_string()),
                purchase_unit_id: row.purchase_unit_id,
                average_cost_locked,
            },
            None => CompanySettings {
                active: true,
                average_cost: cost(&Decimal::default()),
                sale_price: None,
                reorder_level: None,
                purchase_unit_id: None,
                average_cost_locked,
            },
        }
    }
}

/// The product page's stock buttons, each left out without its list's view permission.
/// Quantities are in the stock unit, all of this company's locations.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StockSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    on_hand: Option<String>,
    /// On hand − reserved + still to receive on approved and partially received POs.
    #[serde(skip_serializing_if = "Option::is_none")]
    forecast: Option<String>,
    /// Ordered on this company's POs approved in the last 12 months, not cancelled
    /// (`purchase-orders:view`).
    #[serde(skip_serializing_if = "Option::is_none")]
    purchased: Option<String>,
    unit: String,
}

impl StockSummary {
    /// None on a Service, or when the viewer may see none of the lists. `show_forecast` is
    /// `stock-movements:view`, which the page has already checked for its History.
    async fn load(
        user: &User,
        company: &Company,
        product: &Product,
        show_forecast: bool,
    ) -> laravel::Result<Option<Self>> {
        if product.product_type == ProductType::Service {
            return Ok(None);
        }
        let show_on_hand = user
            .can(CompanyPolicy::allows, (company, &Permission::StockLevelsView))
            .await?;
        let show_purchased = user
            .can(CompanyPolicy::allows, (company, &Permission::PurchaseOrdersView))
            .await?;
        if !show_on_hand && !show_forecast && !show_purchased {
            return Ok(None);
        }
        let (on_hand, reserved) = stock::totals(company.id, product.id).await?;
        let forecast = if show_forecast {
            &(&on_hand - &reserved) + &purchasing::still_to_receive(company.id, product).await?
        } else {
            Decimal::default()
        };
        let purchased = if show_purchased {
            Some(
                purchasing::purchased(company.id, product)
                    .await?
                    .with_scale(3)
                    .to_string(),
            )
        } else {
            None
        };
        let unit = Unit::find_or_fail(product.stock_unit_id).await?;
        Ok(Some(StockSummary {
            on_hand: show_on_hand.then(|| on_hand.with_scale(3).to_string()),
            forecast: show_forecast.then(|| forecast.with_scale(3).to_string()),
            purchased,
            unit: unit.name,
        }))
    }
}

/// The price used here less this company's average cost, per stock unit, before tax.
#[derive(Debug, PartialEq, Serialize)]
struct Margin {
    /// 4 decimals, exact.
    amount: String,
    /// Of the price, rounded half up to 1 decimal.
    percent: String,
}

impl Margin {
    /// None without a price here (a shared price in another currency is none), at a price of 0,
    /// or without a cost (an average cost of 0).
    fn new(price: Option<&Decimal>, average_cost: &Decimal) -> Option<Self> {
        let price = price.filter(|price| !price.is_zero())?;
        if average_cost.is_zero() {
            return None;
        }
        let amount = price - average_cost;
        let percent = round_half_up(&(&amount * Decimal::from(100) / price), 1);
        Some(Margin {
            amount: amount.with_scale(4).to_string(),
            percent: percent.to_string(),
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UnitOption {
    id: i64,
    name: String,
    unit_category_id: i64,
    unit_category_name: String,
    factor: String,
    is_reference: bool,
}

#[derive(Serialize)]
struct CategoryOption {
    value: String,
    label: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Abilities {
    create: bool,
    edit_catalog: bool,
    edit_settings: bool,
    hide: bool,
    change_owner: bool,
}

pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<ProductFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsView))
        .await?;

    let list = query(&company, &filters).await?;
    let page = list
        .ordered
        .clone()
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1);
    let show_cost = stock_levels::shows_cost(&user, &company).await?;
    let rows = Rows::load(&company, &list, page.items(), show_cost).await?;

    let page_keys: Vec<String> = page
        .items()
        .iter()
        .filter_map(|product| list.group_of(product))
        .collect();
    // Counted on the same filters, before any ordering reaches the grouped query.
    let groups = match list.grouping {
        Grouping::Category => category_headers(list.filtered.clone(), page_keys, &list.paths).await?,
        Grouping::Type => type_headers(list.filtered.clone(), page_keys).await?,
        Grouping::None => Vec::new(),
    };

    let products = page
        .appends(&filters)
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/products", company.code))
        .map(|product| rows.row(product));

    let can_create = user
        .can(CompanyPolicy::allows, (&company, &Permission::ProductsCreate))
        .await?;

    Ok(inertia::render(
        "products/Index",
        props! {
            "company" => company,
            "products" => products,
            "groups" => groups,
            "filters" => filters,
            "categories" => category_options(&list.paths),
            "canCreate" => can_create,
        },
    ))
}

/// The products of the list: its search, filters and status, ordered as the page shows them.
pub(crate) struct ProductList {
    /// Filtered, not ordered: the Group by counts start from it.
    filtered: db::Builder<Product>,
    /// Filtered and in page order: Group by, then the sort, then name and id.
    pub(crate) ordered: db::Builder<Product>,
    grouping: Grouping,
    pub(crate) paths: BTreeMap<i64, String>,
}

impl ProductList {
    fn group_of(&self, product: &Product) -> Option<String> {
        match self.grouping {
            Grouping::Category => Some(group_key(product.category_id)),
            Grouping::Type => Some(product.product_type.key().to_owned()),
            Grouping::None => None,
        }
    }
}

/// The list's products in page order: the Products page pages through it and its export reads it
/// whole.
pub(crate) async fn query(company: &Company, filters: &ProductFilters) -> laravel::Result<ProductList> {
    let company_id = company.id;
    let status = match filters.status.as_deref() {
        Some("all") => None,
        Some("archived") => Some(Product::active.eq(false)),
        Some("hidden") => Some(Product::active.eq(true) & Product::hidden_in(company_id)),
        _ => Some(Product::active.eq(true) & !Product::hidden_in(company_id)),
    };
    let all_categories = Category::query().get().await?;
    let paths = Category::paths(&all_categories);
    let categories = filters.category.map(|id| Category::descendants(&all_categories, id));
    let currency = company.currency.as_str();
    // The price used here, as `Product::price_used` picks it.
    let price_here = Expr::from(db::raw!(
        "coalesce((select cp.sale_price from company_products cp where cp.product_id = products.id \
         and cp.company_id = {company_id}), \
         case when products.price_currency = {currency} then products.sale_price end)"
    ));
    // 0.2.0 has no `nulls last` ordering, so products without a price sort by this key first.
    let no_price = price_here.clone().is_null().into_expr();
    let filtered = Product::query()
        .filter(status)
        .when_some(search_term(filters.search.as_deref()), |q, term| {
            q.filter(Product::name.contains(term) | Product::sku.contains(term) | Product::barcode.contains(term))
        })
        .when_some(categories, |q, ids| q.filter(Product::category_id.is_in(ids)))
        .when_some(filters.product_type, |q, kind| q.filter(Product::product_type.eq(kind)));

    let grouping = Grouping::from(filters.group_by.as_deref());
    let path_order = Category::tree_order(&paths, None);
    let mut ordered = match grouping {
        // Path order; products without a category (no position) come last.
        Grouping::Category if !path_order.is_empty() => filtered.clone().order_by(db::raw!(
            "array_position(array[{...path_order}]::bigint[], products.category_id)"
        )),
        // Stocked, then Service.
        Grouping::Type => filtered
            .clone()
            .order_by(Product::product_type.eq(ProductType::Service).into_expr()),
        _ => filtered.clone(),
    };
    ordered = match filters.sort.as_deref() {
        Some("-name") => ordered.order_by(Product::name.desc()),
        Some("sku") => ordered.order_by(Product::sku.asc()),
        Some("-sku") => ordered.order_by(Product::sku.desc()),
        // Products without a price here come last either way.
        Some("price") => ordered.order_by(no_price).order_by(price_here),
        Some("-price") => ordered.order_by(no_price).order_by(price_here.desc()),
        // By name: the tie-breakers below.
        _ => ordered,
    };

    Ok(ProductList {
        filtered,
        ordered: ordered.order_by(Product::name).order_by(Product::id),
        grouping,
        paths,
    })
}

/// What the rows need besides the products: unit and owner names and this company's settings rows.
/// The list and its export both read their rows from here.
pub(crate) struct Rows<'a> {
    company: &'a Company,
    list: &'a ProductList,
    units: HashMap<i64, String>,
    owners: HashMap<i64, String>,
    settings: HashMap<i64, CompanyProduct>,
    /// Whether the rows carry this company's average cost (`products:edit`).
    show_cost: bool,
}

impl<'a> Rows<'a> {
    pub(crate) async fn load(
        company: &'a Company,
        list: &'a ProductList,
        products: &[Product],
        show_cost: bool,
    ) -> laravel::Result<Self> {
        let ids: Vec<i64> = products.iter().map(|product| product.id).collect();
        let mut owner_ids: Vec<i64> = products.iter().map(|product| product.owner_company_id).collect();
        owner_ids.sort_unstable();
        owner_ids.dedup();
        let settings = CompanyProduct::query()
            .filter(CompanyProduct::company_id.eq(company.id) & CompanyProduct::product_id.is_in(ids))
            .get()
            .await?
            .into_iter()
            .map(|row| (row.product_id, row))
            .collect();
        let units = Unit::query()
            .get()
            .await?
            .into_iter()
            .map(|unit| (unit.id, unit.name))
            .collect();
        let owners = Company::query()
            .filter(Company::id.is_in(owner_ids))
            .get()
            .await?
            .into_iter()
            .map(|owner| (owner.id, owner.name))
            .collect();
        Ok(Rows {
            company,
            list,
            units,
            owners,
            settings,
            show_cost,
        })
    }

    pub(crate) fn row(&self, product: Product) -> ProductRow {
        let here = self.settings.get(&product.id);
        let status = match (product.active, here.is_some_and(|row| !row.active)) {
            (false, _) => ProductStatus::Archived,
            (true, true) => ProductStatus::Hidden,
            (true, false) => ProductStatus::Active,
        };
        let (sale_price, price_source) = match product.price_used(here, &self.company.currency) {
            Some((price, source)) => (Some(price), Some(source)),
            None => (None, None),
        };
        ProductRow {
            category_path: product.category_id.and_then(|id| self.list.paths.get(&id).cloned()),
            stock_unit: self.units.get(&product.stock_unit_id).cloned().unwrap_or_default(),
            group_key: self.list.group_of(&product),
            image_url: product.image_url(&self.company.code, ImageSize::Small),
            owner: self.owners.get(&product.owner_company_id).cloned().unwrap_or_default(),
            reorder_level: here.and_then(|row| row.reorder_level.as_ref().map(|level| level.with_scale(3))),
            // Without a settings row the product page shows a cost of 0.0000 too.
            average_cost: self.show_cost.then(|| {
                here.map(|row| row.average_cost.clone())
                    .unwrap_or_default()
                    .with_scale(4)
            }),
            sale_price,
            price_source,
            status,
            product_type: product.product_type,
            id: product.id,
            name: product.name,
            sku: product.sku,
            barcode: product.barcode,
        }
    }
}

/// The list's filters in words, for the export's history entry: `Search "bolt"; Category
/// Hardware / Fasteners; Status Archived; sorted by SKU (Z–A)`, or `No filters`.
pub(crate) fn describe(filters: &ProductFilters, paths: &BTreeMap<i64, String>) -> String {
    let mut parts = Vec::new();
    if let Some(term) = search_term(filters.search.as_deref()) {
        parts.push(format!("Search \"{term}\""));
    }
    if let Some(id) = filters.category {
        let path = paths.get(&id).cloned().unwrap_or_else(|| format!("#{id}"));
        parts.push(format!("Category {path}"));
    }
    if let Some(kind) = filters.product_type {
        parts.push(format!("Type {}", kind.label()));
    }
    match filters.status.as_deref() {
        Some("hidden") => parts.push("Status Hidden".to_owned()),
        Some("archived") => parts.push("Status Archived".to_owned()),
        Some("all") => parts.push("Status All".to_owned()),
        _ => {}
    }
    match filters.group_by.as_deref() {
        Some("category") => parts.push("grouped by Category".to_owned()),
        Some("type") => parts.push("grouped by Type".to_owned()),
        _ => {}
    }
    let sort = match filters.sort.as_deref() {
        Some("name") => Some("Name (A–Z)"),
        Some("-name") => Some("Name (Z–A)"),
        Some("sku") => Some("SKU (A–Z)"),
        Some("-sku") => Some("SKU (Z–A)"),
        Some("price") => Some("Price (low–high)"),
        Some("-price") => Some("Price (high–low)"),
        _ => None,
    };
    if let Some(sort) = sort {
        parts.push(format!("sorted by {sort}"));
    }
    if parts.is_empty() {
        "No filters".to_owned()
    } else {
        parts.join("; ")
    }
}

/// The list's Group by, from its `group_by` (anything else was dropped by the query struct).
#[derive(Clone, Copy)]
enum Grouping {
    None,
    Category,
    Type,
}

impl From<Option<&str>> for Grouping {
    fn from(group_by: Option<&str>) -> Self {
        match group_by {
            Some("category") => Grouping::Category,
            Some("type") => Grouping::Type,
            _ => Grouping::None,
        }
    }
}

/// The Group by Category headers for this page: the category's path, or "No category".
async fn category_headers(
    filtered: db::Builder<Product>,
    page_keys: Vec<String>,
    paths: &BTreeMap<i64, String>,
) -> laravel::Result<Vec<GroupHeader>> {
    let counts: Vec<GroupCount> = filtered
        .select_column(Product::category_id)
        .select((
            Product::category_id.expr().alias("key"),
            col("*").count().alias("count"),
        ))
        .group_by([Product::category_id])
        .get()
        .await?;
    let counts = counts.into_iter().map(|row| (group_key(row.key), row.count)).collect();

    Ok(headers(page_keys, &counts, |key| {
        key.parse::<i64>()
            .ok()
            .and_then(|id| paths.get(&id).cloned())
            .unwrap_or_else(|| "No category".to_owned())
    }))
}

/// The Group by Type headers for this page.
async fn type_headers(filtered: db::Builder<Product>, page_keys: Vec<String>) -> laravel::Result<Vec<GroupHeader>> {
    let counts: Vec<GroupCount<ProductType>> = filtered
        .select_column(Product::product_type)
        .select((
            Product::product_type.expr().alias("key"),
            col("*").count().alias("count"),
        ))
        .group_by([Product::product_type])
        .get()
        .await?;
    let counts = counts
        .into_iter()
        .map(|row| (row.key.key().to_owned(), row.count))
        .collect();

    Ok(headers(page_keys, &counts, |key| {
        ProductType::from_key(key)
            .map(ProductType::label)
            .unwrap_or_default()
            .to_owned()
    }))
}

/// The new-product form, blank or, with `from`, prefilled from that product (Duplicate).
pub async fn create(
    user: Authenticated<User>,
    company: Company,
    Query(new): Query<NewProduct>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsCreate))
        .await?;
    let copy = match new.from {
        Some(id) => {
            user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsView))
                .await?;
            Some(ProductCopy::new(&Product::find_or_fail(id).await?, &company))
        }
        None => None,
    };

    Ok(inertia::render(
        "products/Form",
        props! {
            "product" => None::<ProductDetail>,
            "settings" => None::<CompanySettings>,
            "copy" => copy,
            "units" => unit_options().await?,
            "categories" => category_options(&Category::category_paths().await?),
            "can" => abilities(&user, &company).await?,
            "company" => company,
        },
    ))
}

/// Creates the product with the next automatic SKU of this company's series; a SKU sent with the
/// form is ignored.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<ProductForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsCreate))
        .await?;
    check(&form, None).await?;

    let mut sku = None;
    let saved = audit::transaction(async || {
        let generated = sku.insert(numbering::next_sku(&company).await?);
        create!(Product {
            name: &form.name,
            sku: generated.as_str(),
            barcode: form.barcode.as_deref(),
            category_id: form.category_id,
            product_type: form.product_type,
            unit_category_id: form.unit_category_id,
            stock_unit_id: form.stock_unit_id,
            purchase_unit_id: form.purchase_unit_id,
            description: form.description.as_deref(),
            owner_company_id: company.id,
            price_currency: form.sale_price.is_some().then_some(company.currency.as_str()),
            sale_price: form.sale_price.clone(),
        })
        .await
    })
    .await;
    let saved = match &sku {
        Some(sku) => numbering::explain_taken_sku(saved, sku).await,
        None => saved,
    };
    let product = explain_unique_violation(saved, async || check(&form, None).await).await?;

    inertia::flash("toast", format!("Product {} created.", product.name))?;

    Ok(Redirect::to(format!("/{}/products/{}", company.code, product.id)))
}

/// The product page. `filters` are the query of the list it was opened from (none: the default
/// list), for the previous/next arrows.
pub async fn edit(
    user: Authenticated<User>,
    company: Company,
    product: Product,
    Query(filters): Query<ProductFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsView))
        .await?;

    let settings = CompanyProduct::for_company(company.id, product.id).await?;
    // The average cost, and the margin it gives, are for those who keep it: not for sales or viewers.
    let show_cost = user
        .can(CompanyPolicy::allows, (&company, &Permission::ProductsEdit))
        .await?;
    // Move entries name quantities per location, which only people who see the moves may read.
    let show_moves = user
        .can(CompanyPolicy::allows, (&company, &Permission::StockMovementsView))
        .await?;
    // Supplier price entries name suppliers and their prices.
    let show_supplier_prices = user
        .can(CompanyPolicy::allows, (&company, &Permission::SuppliersView))
        .await?;
    let (company_id, product_id) = (company.id, product.id);
    let history = async move || -> laravel::Result<Vec<audit::HistoryEntry>> {
        let mut hidden: Vec<&str> = Vec::new();
        if !show_moves {
            hidden.push(StockMove::RECORD_TYPE);
        }
        if !show_supplier_prices {
            hidden.push(SupplierPrice::RECORD_TYPE);
        }
        let entries = audit::history_except(company_id, "product", product_id, &hidden).await?;
        Ok(if show_cost {
            entries
        } else {
            audit::without_field(entries, "product_settings", CompanyProduct::AVERAGE_COST)
        })
    };
    // This company's notes only, even on a shared product.
    let notes = async move || notes::for_record(company_id, RecordType::Product, product_id).await;
    let margin = show_cost.then(|| {
        let price = product.price_used(settings.as_ref(), &company.currency);
        let average_cost = settings
            .as_ref()
            .map(|row| row.average_cost.clone())
            .unwrap_or_default();
        Margin::new(price.as_ref().map(|(price, _)| price), &average_cost)
    });
    // Only those who see the cost need to know whether they can type it.
    let average_cost_locked = show_cost && has_moves_here(company.id, product.id).await?;
    // The note box's paperclip.
    let can_attach = Target::Product(product.clone()).can_attach(&user, &company).await?;
    let stock = StockSummary::load(&user, &company, &product, show_moves).await?;
    let (prices_company, prices_product) = (company.clone(), product.clone());
    let supplier_prices = async move || supplier_prices::rows(&prices_company, &prices_product).await;
    let list_company = company.clone();
    let neighbours = async move || -> laravel::Result<Option<list::Neighbours>> {
        let ids: Vec<i64> = query(&list_company, &filters)
            .await?
            .ordered
            .limit(MAX_ROWS as u64 + 1)
            .pluck(Product::id)
            .await?;
        Ok(list::neighbours(&ids, product_id, page_size(filters.per_page)))
    };

    Ok(inertia::render(
        "products/Form",
        props! {
            "history" => inertia::defer(history).rescue(),
            "notes" => inertia::defer(notes).rescue(),
            "neighbours" => inertia::defer(neighbours).group("neighbours").rescue(),
            if show_supplier_prices {
                "supplierPrices" => inertia::defer(supplier_prices).rescue(),
            }
            "product" => Some(ProductDetail::load(&product, &company).await?),
            "settings" => Some(CompanySettings::new(settings.as_ref(), show_cost, average_cost_locked)),
            "canAttach" => can_attach,
            if let Some(stock) = stock {
                "stock" => stock,
            }
            if let Some(margin) = margin {
                "margin" => margin,
            }
            "units" => unit_options().await?,
            "categories" => category_options(&Category::category_paths().await?),
            "can" => abilities(&user, &company).await?,
            "company" => company,
        },
    ))
}

/// Whether the company has moved stock of the product: then only moves change its average cost.
pub(crate) async fn has_moves_here(company_id: i64, product_id: i64) -> laravel::Result<bool> {
    StockMove::query()
        .filter(StockMove::company_id.eq(company_id) & StockMove::product_id.eq(product_id))
        .exists()
        .await
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    product: Product,
    input: ValidRequest<ProductForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CatalogEdit))
        .await?;
    let original = product.clone();
    check(&input, Some(&original)).await?;
    let requested_owner = requested_owner(&user, &original, input.request()).await?;
    let (form, _) = input.into_parts();
    // A price left as the page loaded it keeps what's stored, currency included; a changed one
    // is in this company's currency.
    let loaded = form
        .sale_price_loaded
        .present()
        .map_or(original.sale_price.as_ref(), Option::as_ref);
    let (sale_price, price_currency) = if same_price(form.sale_price.as_ref(), loaded) {
        (original.sale_price.clone(), original.price_currency.clone())
    } else {
        (
            form.sale_price.clone(),
            form.sale_price.is_some().then(|| company.currency.clone()),
        )
    };

    let saved = audit::transaction(async || {
        // The stock engine locks the product row before every move (`FOR SHARE`), so while this
        // save holds it no move lands in any company, and the check below holds until commit.
        let mut product = Product::query()
            .filter(Product::id.eq(product.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let mut errors = InvalidInput::new();
        check_stock_locks(&form, &product, &mut errors).await?;
        if !errors.is_empty() {
            return Err(errors.into());
        }
        let owner_company_id = requested_owner.unwrap_or(product.owner_company_id);
        update!(product {
            name: &form.name,
            barcode: form.barcode.as_deref(),
            category_id: form.category_id,
            product_type: form.product_type,
            stock_unit_id: form.stock_unit_id,
            purchase_unit_id: form.purchase_unit_id,
            description: form.description.as_deref(),
            owner_company_id: owner_company_id,
            sale_price: sale_price.clone(),
            price_currency: price_currency.clone(),
        })
        .await?;
        Ok(product)
    })
    .await;
    let product = explain_unique_violation(saved, async || check(&form, Some(&original)).await).await?;

    inertia::flash("toast", format!("Product {} saved.", product.name))?;

    Ok(Redirect::back())
}

async fn abilities(user: &User, company: &Company) -> laravel::Result<Abilities> {
    let can = async |permission: Permission| user.can(CompanyPolicy::allows, (company, &permission)).await;
    Ok(Abilities {
        create: can(Permission::ProductsCreate).await?,
        edit_catalog: can(Permission::CatalogEdit).await?,
        edit_settings: can(Permission::ProductsEdit).await?,
        hide: can(Permission::ProductsDelete).await?,
        change_owner: user.is_super_admin,
    })
}

/// The owner a super admin asked for, or `None` to keep the owner the locked row has (apply it
/// inside the save's transaction, so a change made meanwhile isn't undone). Only a super admin
/// changes it, and only to an active company; the current owner stays even when it's no longer
/// active.
async fn requested_owner(user: &User, product: &Product, request: &Request) -> laravel::Result<Option<i64>> {
    if !user.is_super_admin {
        return Ok(None);
    }
    let change: OwnerChange = request.validate().await?;
    match change.owner_company_id {
        Some(id) if id != product.owner_company_id => {
            if !Company::find(id).await?.is_some_and(|company| company.is_active) {
                invalid!(owner_company_id => "Pick an active company.");
            }
            Ok(Some(id))
        }
        _ => Ok(None),
    }
}

/// Prices are the same when their amounts are, whatever their scale ("12.5" and "12.5000").
fn same_price(a: Option<&Decimal>, b: Option<&Decimal>) -> bool {
    a.map(Decimal::normalized) == b.map(Decimal::normalized)
}

fn price_text(price: &Decimal) -> String {
    price.with_scale(4).to_string()
}

/// Every unit, grouped by unit category and then by factor, for the unit pickers.
async fn unit_options() -> laravel::Result<Vec<UnitOption>> {
    let categories: HashMap<i64, String> = UnitCategory::query()
        .get()
        .await?
        .into_iter()
        .map(|category| (category.id, category.name))
        .collect();
    let units = Unit::query()
        .order_by(Unit::unit_category_id)
        .order_by(Unit::factor)
        .order_by(Unit::name)
        .get()
        .await?;

    Ok(units
        .into_iter()
        .map(|unit| UnitOption {
            unit_category_name: categories.get(&unit.unit_category_id).cloned().unwrap_or_default(),
            factor: unit.factor.normalized().to_string(),
            id: unit.id,
            name: unit.name,
            unit_category_id: unit.unit_category_id,
            is_reference: unit.is_reference,
        })
        .collect())
}

/// Every category with its path as the label, sorted by path.
fn category_options(paths: &BTreeMap<i64, String>) -> Vec<CategoryOption> {
    let mut options: Vec<CategoryOption> = paths
        .iter()
        .map(|(id, path)| CategoryOption {
            value: id.to_string(),
            label: path.clone(),
        })
        .collect();
    options.sort_by_key(|option| option.label.to_lowercase());
    options
}

/// Every check of the product form, so all their errors show at once. The composite keys and
/// unique indexes are the last guard.
async fn check(form: &ProductForm, product: Option<&Product>) -> laravel::Result<()> {
    let mut errors = InvalidInput::new();
    // Other companies' purchase units and (from Sprint 8) stock are in the product's unit category.
    if product.is_some_and(|product| product.unit_category_id != form.unit_category_id) {
        errors.add(
            "unit_category_id",
            "The unit category can't change once the product exists. Make a new product instead.",
        );
    }
    check_units(form, &mut errors).await?;
    check_barcode(form, product.map(|product| product.id), &mut errors).await?;
    if let Some(product) = product {
        check_stock_locks(form, product, &mut errors).await?;
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }
    Ok(())
}

/// Once the product has stock moves or is on a purchase order line in any company, its type and
/// stock unit stay: the moves, levels, costs and what's still to receive are counted in that
/// unit (decided 2026-12-10 for POs). `update` runs it again under the product's lock; a new PO
/// line must lock the product row too (`FOR SHARE`, as the stock engine does) for this to hold.
async fn check_stock_locks(form: &ProductForm, product: &Product, errors: &mut InvalidInput) -> laravel::Result<()> {
    let changes_type = form.product_type != product.product_type;
    let changes_unit = form.stock_unit_id != product.stock_unit_id;
    if !(changes_type || changes_unit) {
        return Ok(());
    }
    let because = if has_moves(product.id).await? {
        "has stock moves"
    } else if purchasing::is_ordered(product.id).await? {
        "is on a purchase order"
    } else {
        return Ok(());
    };
    if changes_type {
        errors.add(
            "product_type",
            format!("The type can't change once the product {because}."),
        );
    }
    if changes_unit {
        errors.add(
            "stock_unit_id",
            format!("The stock unit can't change once the product {because}."),
        );
    }
    Ok(())
}

/// Whether any company has moved stock of the product.
async fn has_moves(product_id: i64) -> laravel::Result<bool> {
    StockMove::query()
        .filter(StockMove::product_id.eq(product_id))
        .exists()
        .await
}

/// Both units must be in the product's unit category.
async fn check_units(form: &ProductForm, errors: &mut InvalidInput) -> laravel::Result<()> {
    let units = Unit::query()
        .filter(Unit::id.is_in([form.stock_unit_id, form.purchase_unit_id]))
        .get()
        .await?;
    let category = UnitCategory::find_or_fail(form.unit_category_id).await?;

    for (field, id) in [
        ("stock_unit_id", form.stock_unit_id),
        ("purchase_unit_id", form.purchase_unit_id),
    ] {
        let fits = units
            .iter()
            .any(|unit| unit.id == id && unit.unit_category_id == form.unit_category_id);
        if !fits {
            errors.add(field, format!("Pick a unit of {}.", category.name.to_lowercase()));
        }
    }
    Ok(())
}

/// Names the product that already has the barcode, archived products included.
async fn check_barcode(form: &ProductForm, except: Option<i64>, errors: &mut InvalidInput) -> laravel::Result<()> {
    let Some(barcode) = form.barcode.as_deref() else {
        return Ok(());
    };
    let owner = Product::query()
        .filter(Product::barcode.eq(barcode) & Product::id.ne(except.unwrap_or(0)))
        .first()
        .await?;
    if let Some(owner) = owner {
        errors.add("barcode", already_used_by(&owner));
    }
    Ok(())
}

fn already_used_by(product: &Product) -> String {
    let archived = if product.active { "" } else { " (archived)" };
    format!("Already used by {}{archived}.", product.name)
}
