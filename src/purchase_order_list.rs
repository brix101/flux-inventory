//! The Purchase orders list: its query struct, the query the page, its export and the PO page's
//! arrows share, its rows, Group by headers and its filters in words.

use std::collections::HashMap;

use laravel::db::{self, Expr, IntoExpr, col};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::list::{GroupCount, GroupHeader, group_key, headers, search_term};
use crate::models::{Company, Partner, PoState, Product, PurchaseOrder, PurchaseOrderLine, User};
use crate::{approvals, numbering, purchasing};

/// The list's search, filters, Group by, sort and page size, in the URL.
#[laravel::query]
#[derive(Serialize)]
pub struct PurchaseOrderListQuery {
    /// Number or supplier name. Cut to [`crate::list::MAX_SEARCH_CHARS`] by [`search_term`],
    /// never dropped.
    pub search: Option<String>,
    pub state: Option<PoState>,
    pub supplier: Option<i64>,
    /// POs with a line for this product (the product page's Purchased button).
    pub product: Option<i64>,
    /// `1`: only POs waiting for approval.
    #[validate(one_of("1"))]
    pub to_approve: Option<String>,
    /// `1`: "Waiting for me", the requests this user could decide now ([`waiting_for_me`]).
    #[validate(one_of("1"))]
    pub waiting_for_me: Option<String>,
    /// `1`: only late POs ([`purchasing::is_late`]: approved or partially received, expected
    /// before today in the company's timezone).
    #[validate(one_of("1"))]
    pub late: Option<String>,
    #[validate(one_of(
        "number",
        "-number",
        "created",
        "-created",
        "expected",
        "-expected",
        "total",
        "-total"
    ))]
    pub sort: Option<String>,
    #[validate(one_of("state", "supplier"))]
    pub group_by: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    pub per_page: Option<u64>,
}

/// The list's Group by, from its `group_by` (anything else was dropped by the query struct).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grouping {
    None,
    State,
    Supplier,
}

impl Grouping {
    fn of(group_by: Option<&str>) -> Self {
        match group_by {
            Some("state") => Grouping::State,
            Some("supplier") => Grouping::Supplier,
            _ => Grouping::None,
        }
    }

    /// The row's group key: its state key or supplier id; `None` when not grouped.
    pub fn key_of(self, order: &PurchaseOrder) -> Option<String> {
        match self {
            Grouping::State => Some(order.state.key().to_owned()),
            Grouping::Supplier => Some(group_key(Some(order.supplier_id))),
            Grouping::None => None,
        }
    }
}

/// This company's POs matching the list's search and filters.
pub struct PurchaseOrderList {
    /// Filtered, not ordered: the Group by counts start from it.
    pub filtered: db::Builder<PurchaseOrder>,
    /// Filtered and in page order: Group by, then the sort, then newest first.
    pub ordered: db::Builder<PurchaseOrder>,
    pub grouping: Grouping,
}

/// The "Waiting for me" filter for `user` when the query asks for it (`approvals::waiting_for`:
/// what they could decide now), for [`query`].
pub async fn waiting_for_me(
    user: &User,
    company: &Company,
    q: &PurchaseOrderListQuery,
) -> laravel::Result<Option<db::Condition>> {
    if q.waiting_for_me.is_none() {
        return Ok(None);
    }
    Ok(Some(approvals::waiting_for::<PurchaseOrder>(user, company).await?))
}

/// The list's POs in page order, only this company's: the page pages through it, the export reads
/// it whole and the PO page plucks its ids for the arrows. `waiting` is [`waiting_for_me`]'s
/// condition; with Waiting for me asked and no condition given, nothing matches (there is nobody
/// to wait for).
pub fn query(company: &Company, q: &PurchaseOrderListQuery, waiting: Option<db::Condition>) -> PurchaseOrderList {
    let company_id = company.id;
    let waiting = match (q.waiting_for_me.is_some(), waiting) {
        (false, _) => None,
        (true, Some(condition)) => Some(condition),
        (true, None) => Some(db::raw!("false").into()),
    };
    let filtered = PurchaseOrder::query()
        .filter(PurchaseOrder::company_id.eq(company_id))
        .when_some(waiting, |query, condition| query.filter(condition))
        .when_some(q.state, |query, state| query.filter(PurchaseOrder::state.eq(state)))
        // With another state chosen too, nothing matches, like any two filters.
        .when(q.to_approve.is_some(), |query| {
            query.filter(PurchaseOrder::state.eq(PoState::ToApprove))
        })
        .when_some(q.supplier, |query, id| query.filter(PurchaseOrder::supplier_id.eq(id)))
        .when(q.late.is_some(), |query| {
            query.filter(
                PurchaseOrder::state.is_in(PoState::OPEN_FOR_RECEIPT.to_vec())
                    & PurchaseOrder::expected_date.lt(numbering::company_today(company)),
            )
        })
        .when_some(q.product, |query, id| {
            query.filter(
                PurchaseOrder::id.is_in(
                    PurchaseOrderLine::query()
                        .filter(PurchaseOrderLine::company_id.eq(company_id) & PurchaseOrderLine::product_id.eq(id))
                        .select_column(PurchaseOrderLine::purchase_order_id),
                ),
            )
        })
        .when_some(search_term(q.search.as_deref()), |query, term| {
            let suppliers = Partner::query()
                .filter(Partner::name.contains(term))
                .select_column(Partner::id);
            query.filter(PurchaseOrder::number.contains(term) | PurchaseOrder::supplier_id.is_in(suppliers))
        });

    let grouping = Grouping::of(q.group_by.as_deref());
    let mut ordered = match grouping {
        Grouping::State => filtered.clone().order_by(state_position()),
        Grouping::Supplier => filtered
            .clone()
            .order_by(Expr::from(db::raw!(
                "(select p.name from partners p where p.id = purchase_orders.supplier_id)"
            )))
            .order_by(PurchaseOrder::supplier_id),
        Grouping::None => filtered.clone(),
    };
    // 0.2.0 has no `nulls last`: POs without an expected date sort after the others either way.
    let no_expected_date = || PurchaseOrder::expected_date.is_null().into_expr();
    ordered = match q.sort.as_deref() {
        Some("number") => ordered.order_by(PurchaseOrder::number.asc()),
        Some("-number") => ordered.order_by(PurchaseOrder::number.desc()),
        Some("created") => ordered
            .order_by(PurchaseOrder::created_at.asc())
            .order_by(PurchaseOrder::id.asc()),
        Some("expected") => ordered
            .order_by(no_expected_date())
            .order_by(PurchaseOrder::expected_date.asc()),
        Some("-expected") => ordered
            .order_by(no_expected_date())
            .order_by(PurchaseOrder::expected_date.desc()),
        Some("total") => ordered.order_by(PurchaseOrder::total.asc()),
        Some("-total") => ordered.order_by(PurchaseOrder::total.desc()),
        // Newest first: the tie-breakers below.
        _ => ordered,
    };

    PurchaseOrderList {
        filtered,
        ordered: ordered
            .order_by(PurchaseOrder::created_at.desc())
            .order_by(PurchaseOrder::id.desc()),
        grouping,
    }
}

/// The state's place in [`PoState::ALL`] (draft first, cancelled last), for Group by State.
fn state_position() -> Expr {
    let [draft, to_approve, approved, partially_received, received, cancelled] = PoState::ALL.map(PoState::key);
    Expr::from(db::raw!(
        "case purchase_orders.state when {draft} then 0 when {to_approve} then 1 when {approved} then 2 \
         when {partially_received} then 3 when {received} then 4 when {cancelled} then 5 else 6 end"
    ))
}

/// A row of the Purchase orders list (`PurchaseOrderListRow` in `types/purchasing.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchaseOrderRow {
    pub id: i64,
    pub number: String,
    pub supplier: String,
    pub created_at: Timestamp,
    pub expected_date: Option<Date>,
    pub state: PoState,
    /// 2 decimals, in the company's currency.
    pub total: Decimal,
    pub created_by: Option<String>,
    /// Approved or partially received and past its company-local expected date.
    pub late: bool,
    /// The row's group when the list is grouped: its state key or supplier id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_key: Option<String>,
}

/// What the rows need besides the POs: supplier and creator names. The list and its export both
/// read their rows from here.
pub struct Rows {
    grouping: Grouping,
    /// The company's local date, for [`PurchaseOrderRow::late`].
    today: Date,
    suppliers: HashMap<i64, String>,
    users: HashMap<i64, String>,
}

impl Rows {
    pub async fn load(company: &Company, grouping: Grouping, orders: &[PurchaseOrder]) -> laravel::Result<Self> {
        let supplier_ids: Vec<i64> = orders.iter().map(|order| order.supplier_id).collect();
        let user_ids: Vec<i64> = orders.iter().filter_map(|order| order.created_by).collect();
        Ok(Rows {
            grouping,
            today: numbering::company_today(company),
            suppliers: supplier_names(supplier_ids).await?,
            users: User::query()
                .filter(User::id.is_in(user_ids))
                .get()
                .await?
                .into_iter()
                .map(|user| (user.id, user.name))
                .collect(),
        })
    }

    pub fn row(&self, order: PurchaseOrder) -> PurchaseOrderRow {
        PurchaseOrderRow {
            group_key: self.grouping.key_of(&order),
            supplier: self.supplier(order.supplier_id),
            created_by: order.created_by.and_then(|id| self.users.get(&id).cloned()),
            total: order.total.with_scale(2),
            late: purchasing::is_late(order.state, order.expected_date, self.today),
            id: order.id,
            number: order.number,
            created_at: order.created_at,
            expected_date: order.expected_date,
            state: order.state,
        }
    }

    fn supplier(&self, id: i64) -> String {
        self.suppliers.get(&id).cloned().unwrap_or_else(|| format!("#{id}"))
    }
}

async fn supplier_names(ids: Vec<i64>) -> laravel::Result<HashMap<i64, String>> {
    Ok(Partner::query()
        .filter(Partner::id.is_in(ids))
        .get()
        .await?
        .into_iter()
        .map(|partner| (partner.id, partner.name))
        .collect())
}

/// The Group by headers for this page, counted on the same filters across every page.
pub async fn group_headers(
    list: &PurchaseOrderList,
    page_keys: Vec<String>,
    rows: &Rows,
) -> laravel::Result<Vec<GroupHeader>> {
    match list.grouping {
        Grouping::None => Ok(Vec::new()),
        Grouping::State => {
            let counts: Vec<GroupCount<PoState>> = list
                .filtered
                .clone()
                .select_column(PurchaseOrder::state)
                .select((
                    PurchaseOrder::state.expr().alias("key"),
                    col("*").count().alias("count"),
                ))
                .group_by([PurchaseOrder::state])
                .get()
                .await?;
            let counts = counts
                .into_iter()
                .map(|row| (row.key.key().to_owned(), row.count))
                .collect();
            Ok(headers(page_keys, &counts, |key| {
                PoState::from_key(key).map_or_else(|| key.to_owned(), |state| state.label().to_owned())
            }))
        }
        Grouping::Supplier => {
            let page_ids: Vec<i64> = page_keys.iter().filter_map(|key| key.parse().ok()).collect();
            let counts: Vec<GroupCount<i64>> = list
                .filtered
                .clone()
                .filter(PurchaseOrder::supplier_id.is_in(page_ids))
                .select_column(PurchaseOrder::supplier_id)
                .select((
                    PurchaseOrder::supplier_id.expr().alias("key"),
                    col("*").count().alias("count"),
                ))
                .group_by([PurchaseOrder::supplier_id])
                .get()
                .await?;
            let counts = counts.into_iter().map(|row| (row.key.to_string(), row.count)).collect();
            Ok(headers(page_keys, &counts, |key| {
                key.parse().map_or_else(|_| key.to_owned(), |id| rows.supplier(id))
            }))
        }
    }
}

/// A filter's chosen value with its label, so its chip names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FilterOption {
    pub value: String,
    pub label: String,
}

/// The suppliers of this company's POs: the Supplier filter's options and the only names its
/// chip and the export's history entry may show.
fn po_suppliers(company: &Company) -> db::Builder<Partner> {
    Partner::query().filter(
        Partner::id.is_in(
            PurchaseOrder::query()
                .filter(PurchaseOrder::company_id.eq(company.id))
                .select_column(PurchaseOrder::supplier_id),
        ),
    )
}

/// The suppliers of this company's POs, by name: the Supplier filter's options.
pub async fn supplier_options(company: &Company) -> laravel::Result<Vec<FilterOption>> {
    let mut options: Vec<FilterOption> = po_suppliers(company)
        .get()
        .await?
        .into_iter()
        .map(|partner| FilterOption {
            value: partner.id.to_string(),
            label: partner.name,
        })
        .collect();
    options.sort_by_key(|option| option.label.to_lowercase());
    Ok(options)
}

/// The product of `?product=` (from the product page's Purchased button), so its chip shows its
/// name.
pub async fn product_option(product: Option<i64>) -> laravel::Result<Option<FilterOption>> {
    let Some(id) = product else { return Ok(None) };
    let product = Product::query().filter(Product::id.eq(id)).first().await?;
    Ok(Some(FilterOption {
        value: id.to_string(),
        label: product.map_or_else(|| format!("#{id}"), |product| product.name),
    }))
}

/// The list's filters in words, for the export's history entry: `Search "PO26"; State Approved;
/// Supplier Acme Supply; Product Hex bolt M8; To approve; Late; grouped by Supplier; sorted by Total
/// (high–low)`, or `No filters`. A supplier is named only when it supplies one of this company's
/// POs (any other id, a customer's say, stays `#id`).
pub async fn describe(company: &Company, q: &PurchaseOrderListQuery) -> laravel::Result<String> {
    let mut parts = Vec::new();
    if let Some(term) = search_term(q.search.as_deref()) {
        parts.push(format!("Search \"{term}\""));
    }
    if let Some(state) = q.state {
        parts.push(format!("State {}", state.label()));
    }
    if let Some(id) = q.supplier {
        let supplier = po_suppliers(company).filter(Partner::id.eq(id)).first().await?;
        parts.push(format!(
            "Supplier {}",
            supplier.map_or_else(|| format!("#{id}"), |partner| partner.name)
        ));
    }
    if let Some(product) = product_option(q.product).await? {
        parts.push(format!("Product {}", product.label));
    }
    if q.to_approve.is_some() {
        parts.push("To approve".to_owned());
    }
    if q.waiting_for_me.is_some() {
        parts.push("Waiting for me".to_owned());
    }
    if q.late.is_some() {
        parts.push("Late".to_owned());
    }
    match Grouping::of(q.group_by.as_deref()) {
        Grouping::State => parts.push("grouped by State".to_owned()),
        Grouping::Supplier => parts.push("grouped by Supplier".to_owned()),
        Grouping::None => {}
    }
    let sort = match q.sort.as_deref() {
        Some("number") => Some("Number (A–Z)"),
        Some("-number") => Some("Number (Z–A)"),
        Some("created") => Some("Created (oldest first)"),
        Some("-created") => Some("Created (newest first)"),
        Some("expected") => Some("Expected date (earliest first)"),
        Some("-expected") => Some("Expected date (latest first)"),
        Some("total") => Some("Total (low–high)"),
        Some("-total") => Some("Total (high–low)"),
        _ => None,
    };
    if let Some(sort) = sort {
        parts.push(format!("sorted by {sort}"));
    }
    Ok(if parts.is_empty() {
        "No filters".to_owned()
    } else {
        parts.join("; ")
    })
}
