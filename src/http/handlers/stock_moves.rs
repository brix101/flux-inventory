use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::access::Permission;
use crate::export;
use crate::http::handlers::stock_levels::shows_cost;
use crate::list::{page_size, search_term};
use crate::models::{
    AdjustmentReason, Company, CompanyPolicy, Location, MoveKind, Product, Receipt, StockMove, Unit, User,
};

#[laravel::query]
#[derive(Serialize)]
pub struct MoveFilters {
    /// Cut to [`crate::list::MAX_SEARCH_CHARS`] by [`search_term`], never dropped.
    search: Option<String>,
    product: Option<i64>,
    /// Either end of the move.
    location: Option<i64>,
    kind: Option<MoveKind>,
    reason: Option<AdjustmentReason>,
    from: Option<Date>,
    to: Option<Date>,
    #[validate(one_of("25", "50", "100"))]
    per_page: Option<u64>,
}

/// A row of the Moves list (`MoveRow` in `types/stock.ts`), in the product's stock unit.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MoveRow {
    id: i64,
    pub(crate) created_at: Timestamp,
    pub(crate) product_id: i64,
    pub(crate) product: String,
    pub(crate) sku: String,
    /// None: it came into the company's stock.
    pub(crate) from: Option<String>,
    /// None: it left the company's stock.
    pub(crate) to: Option<String>,
    pub(crate) quantity: Decimal,
    pub(crate) unit: String,
    pub(crate) kind: MoveKind,
    pub(crate) reason: Option<AdjustmentReason>,
    pub(crate) note: Option<String>,
    pub(crate) user_name: Option<String>,
    /// The document it came from (a receipt's `RCPT2600001`); empty for manual moves.
    pub(crate) document: Option<String>,
    /// The document's page, only for people who may open it (a receipt: `purchase-orders:view`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) document_url: Option<String>,
    /// Per stock unit; only for people who see costs (`products:edit`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) unit_cost: Option<Decimal>,
}

#[derive(Serialize)]
struct SelectOption {
    value: String,
    label: String,
}

/// Moves: the stock ledger, newest first (`stock-movements:view`).
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<MoveFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::StockMovementsView))
        .await?;

    let show_cost = shows_cost(&user, &company).await?;
    let link_receipts = user
        .can(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await?;
    let page = query(&company, &filters)
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1);
    let rows = Rows::load(&company, page.items(), show_cost, link_receipts).await?;
    let moves = page
        .appends(&filters)
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/stock/moves", company.code))
        .map(|stock_move| rows.row(stock_move));

    let product_filter = product_filter(filters.product).await?;
    let locations = location_options(&company).await?;

    Ok(inertia::render(
        "stock/Moves",
        props! {
            "moves" => moves,
            "filters" => filters,
            "productFilter" => product_filter,
            "canSeeCost" => show_cost,
            "locations" => locations,
            "kinds" => MoveKind::ALL
                .into_iter()
                .map(|kind| SelectOption { value: kind.key().to_owned(), label: kind.label().to_owned() })
                .collect::<Vec<_>>(),
            "reasons" => AdjustmentReason::ALL
                .into_iter()
                .map(|reason| SelectOption { value: reason.key().to_owned(), label: reason.label().to_owned() })
                .collect::<Vec<_>>(),
            "company" => company,
        },
    ))
}

/// This company's moves matching the filters, newest first: the Moves page and its export share
/// it. Dates are days in the company's timezone.
pub(crate) fn query(company: &Company, filters: &MoveFilters) -> db::Builder<StockMove> {
    // A date the calendar can't hold (like the day after 9999-12-31) means no limit on that side.
    // The zone the export names too: UTC when the company's can't be read.
    let timezone = export::timezone(company);
    let start_of = |date: Date| -> Option<Timestamp> {
        Some(
            date.at(0, 0, 0, 0)
                .to_zoned_datetime(timezone.clone())
                .ok()?
                .timestamp(),
        )
    };
    let from = filters.from.and_then(start_of);
    let until = filters.to.and_then(|d| d.tomorrow().ok()).and_then(start_of);

    StockMove::query()
        .filter(StockMove::company_id.eq(company.id))
        .when_some(filters.product, |q, id| q.filter(StockMove::product_id.eq(id)))
        .when_some(filters.location, |q, id| {
            q.filter(StockMove::from_location_id.eq(id) | StockMove::to_location_id.eq(id))
        })
        .when_some(filters.kind, |q, kind| q.filter(StockMove::kind.eq(kind)))
        .when_some(filters.reason, |q, reason| q.filter(StockMove::reason.eq(reason)))
        .when_some(from, |q, from| q.filter(StockMove::created_at.ge(from)))
        .when_some(until, |q, until| q.filter(StockMove::created_at.lt(until)))
        .when_some(search_term(filters.search.as_deref()), |q, term| {
            let products = Product::query()
                .filter(Product::name.contains(term) | Product::sku.contains(term))
                .select_column(Product::id);
            q.filter(StockMove::product_id.is_in(products) | StockMove::note.contains(term))
        })
        .order_by(StockMove::created_at.desc())
        .order_by(StockMove::id.desc())
}

/// What the rows need besides the moves: product, unit, location and user names, and the numbers
/// of the receipts they came from.
pub(crate) struct Rows {
    company_code: String,
    products: HashMap<i64, Product>,
    units: HashMap<i64, String>,
    locations: HashMap<i64, String>,
    users: HashMap<i64, String>,
    receipts: HashMap<i64, String>,
    show_cost: bool,
    /// Whether a receipt's number links to its page (`purchase-orders:view`).
    link_receipts: bool,
}

impl Rows {
    pub(crate) async fn load(
        company: &Company,
        moves: &[StockMove],
        show_cost: bool,
        link_receipts: bool,
    ) -> laravel::Result<Self> {
        let receipt_ids: Vec<i64> = moves
            .iter()
            .filter(|stock_move| stock_move.source_type.as_deref() == Some(Receipt::SOURCE_TYPE))
            .filter_map(|stock_move| stock_move.source_id)
            .collect();
        let receipts = Receipt::query()
            .filter(Receipt::company_id.eq(company.id) & Receipt::id.is_in(receipt_ids))
            .get()
            .await?
            .into_iter()
            .map(|receipt| (receipt.id, receipt.number))
            .collect();
        let product_ids: Vec<i64> = moves.iter().map(|stock_move| stock_move.product_id).collect();
        let user_ids: Vec<i64> = moves.iter().filter_map(|stock_move| stock_move.user_id).collect();
        let products = Product::query()
            .filter(Product::id.is_in(product_ids))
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
        let users = User::query()
            .filter(User::id.is_in(user_ids))
            .get()
            .await?
            .into_iter()
            .map(|user| (user.id, user.name))
            .collect();
        Ok(Rows {
            company_code: company.code.clone(),
            products,
            units,
            locations: Location::full_names(company.id).await?,
            users,
            receipts,
            show_cost,
            link_receipts,
        })
    }

    pub(crate) fn row(&self, stock_move: StockMove) -> MoveRow {
        let product = self.products.get(&stock_move.product_id);
        let receipt = match (stock_move.source_type.as_deref(), stock_move.source_id) {
            (Some(Receipt::SOURCE_TYPE), Some(id)) => self.receipts.get(&id).map(|number| (id, number.clone())),
            _ => None,
        };
        let document_url = receipt
            .as_ref()
            .filter(|_| self.link_receipts)
            .map(|(id, _)| format!("/{}/receipts/{id}", self.company_code));
        let location =
            |id: Option<i64>| id.map(|id| self.locations.get(&id).cloned().unwrap_or_else(|| format!("#{id}")));
        MoveRow {
            product: product.map(|product| product.name.clone()).unwrap_or_default(),
            sku: product.map(|product| product.sku.clone()).unwrap_or_default(),
            unit: product
                .and_then(|product| self.units.get(&product.stock_unit_id).cloned())
                .unwrap_or_default(),
            from: location(stock_move.from_location_id),
            to: location(stock_move.to_location_id),
            user_name: stock_move.user_id.and_then(|id| self.users.get(&id).cloned()),
            unit_cost: self.show_cost.then(|| stock_move.unit_cost.with_scale(4)),
            quantity: stock_move.quantity.with_scale(3),
            document: receipt.map(|(_, number)| number),
            document_url,
            id: stock_move.id,
            created_at: stock_move.created_at,
            product_id: stock_move.product_id,
            kind: stock_move.kind,
            reason: stock_move.reason,
            note: stock_move.note,
        }
    }
}

/// The product of `?product=` (from the product page's Forecast button), so its filter chip shows
/// its name.
async fn product_filter(product: Option<i64>) -> laravel::Result<Option<SelectOption>> {
    let Some(id) = product else { return Ok(None) };
    let product = Product::query().filter(Product::id.eq(id)).first().await?;
    Ok(Some(SelectOption {
        value: id.to_string(),
        label: product.map_or_else(|| format!("#{id}"), |product| product.name),
    }))
}

/// Every location of the company, archived ones too (old moves name them), by name.
async fn location_options(company: &Company) -> laravel::Result<Vec<SelectOption>> {
    let mut options: Vec<SelectOption> = Location::full_names(company.id)
        .await?
        .into_iter()
        .map(|(id, name)| SelectOption {
            value: id.to_string(),
            label: name,
        })
        .collect();
    options.sort_by(|a, b| a.label.cmp(&b.label));
    Ok(options)
}

/// The list's filters in words, for the export's history entry: `Search "bolt"; Kind Receipt;
/// From 2026-12-01`, or `No filters`.
pub(crate) async fn describe(company: &Company, filters: &MoveFilters) -> laravel::Result<String> {
    let mut parts = Vec::new();
    if let Some(term) = search_term(filters.search.as_deref()) {
        parts.push(format!("Search \"{term}\""));
    }
    if let Some(product) = product_filter(filters.product).await? {
        parts.push(format!("Product {}", product.label));
    }
    if let Some(id) = filters.location {
        let name = Location::full_names(company.id).await?.remove(&id);
        parts.push(format!("Location {}", name.unwrap_or_else(|| format!("#{id}"))));
    }
    if let Some(kind) = filters.kind {
        parts.push(format!("Kind {}", kind.label()));
    }
    if let Some(reason) = filters.reason {
        parts.push(format!("Reason {}", reason.label()));
    }
    if let Some(from) = filters.from {
        parts.push(format!("From {from}"));
    }
    if let Some(to) = filters.to {
        parts.push(format!("To {to}"));
    }
    Ok(if parts.is_empty() {
        "No filters".to_owned()
    } else {
        parts.join("; ")
    })
}
