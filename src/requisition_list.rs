//! Purchase → Requisitions: its query struct, the query the page, its export and the requisition
//! page's arrows share, its rows, Group by headers and its filters in words.

use std::collections::HashMap;

use laravel::db::{self, Expr, IntoExpr, col};
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::approvals;
use crate::list::{GroupCount, GroupHeader, headers, product_filter, search_term};
use crate::models::{Company, PurchaseOrder, Requisition, RequisitionLine, RequisitionState, User};

/// The list's search, filters, Group by, sort and page size, in the URL.
#[laravel::query]
#[derive(Serialize)]
pub struct RequisitionListQuery {
    /// Part of the number. Cut to [`crate::list::MAX_SEARCH_CHARS`] by [`search_term`], never
    /// dropped.
    pub search: Option<String>,
    pub state: Option<RequisitionState>,
    /// Requisitions with a line for this product.
    pub product: Option<i64>,
    /// Needed on or after this day.
    pub from: Option<Date>,
    /// Needed on or before this day.
    pub to: Option<Date>,
    /// `1`: only requisitions waiting for approval.
    #[validate(one_of("1"))]
    pub to_approve: Option<String>,
    /// `1`: "Waiting for me", the requests this user could decide now ([`waiting_for_me`]).
    #[validate(one_of("1"))]
    pub waiting_for_me: Option<String>,
    #[validate(one_of("number", "-number", "created", "-created", "needed", "-needed"))]
    pub sort: Option<String>,
    #[validate(one_of("state"))]
    pub group_by: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    pub per_page: Option<u64>,
}

/// The list's Group by, from its `group_by` (anything else was dropped by the query struct).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grouping {
    None,
    State,
}

impl Grouping {
    fn of(group_by: Option<&str>) -> Self {
        match group_by {
            Some("state") => Grouping::State,
            _ => Grouping::None,
        }
    }

    /// The row's group key: its state key; `None` when not grouped.
    pub fn key_of(self, requisition: &Requisition) -> Option<String> {
        match self {
            Grouping::State => Some(requisition.state.key().to_owned()),
            Grouping::None => None,
        }
    }
}

/// This company's requisitions matching the list's search and filters.
pub struct RequisitionList {
    /// Filtered, not ordered: the Group by counts start from it.
    pub filtered: db::Builder<Requisition>,
    /// Filtered and in page order: Group by, then the sort, then newest first.
    pub ordered: db::Builder<Requisition>,
    pub grouping: Grouping,
}

/// The "Waiting for me" filter for `user` when the query asks for it (`approvals::waiting_for`:
/// what they could decide now), for [`query`].
pub async fn waiting_for_me(
    user: &User,
    company: &Company,
    q: &RequisitionListQuery,
) -> laravel::Result<Option<db::Condition>> {
    if q.waiting_for_me.is_none() {
        return Ok(None);
    }
    Ok(Some(approvals::waiting_for::<Requisition>(user, company).await?))
}

/// The list's requisitions in page order, only this company's: the page pages through it, the
/// export reads it whole and the requisition page plucks its ids for the arrows. `waiting` is
/// [`waiting_for_me`]'s condition; with Waiting for me asked and no condition given, nothing
/// matches.
pub fn query(company: &Company, q: &RequisitionListQuery, waiting: Option<db::Condition>) -> RequisitionList {
    let company_id = company.id;
    let waiting = match (q.waiting_for_me.is_some(), waiting) {
        (false, _) => None,
        (true, Some(condition)) => Some(condition),
        (true, None) => Some(db::raw!("false").into()),
    };
    let filtered = Requisition::query()
        .filter(Requisition::company_id.eq(company_id))
        .when_some(waiting, |query, condition| query.filter(condition))
        .when_some(q.state, |query, state| query.filter(Requisition::state.eq(state)))
        // With another state chosen too, nothing matches, like any two filters.
        .when(q.to_approve.is_some(), |query| {
            query.filter(Requisition::state.eq(RequisitionState::ToApprove))
        })
        .when_some(q.product, |query, id| {
            query.filter(
                Requisition::id.is_in(
                    RequisitionLine::query()
                        .filter(RequisitionLine::company_id.eq(company_id) & RequisitionLine::product_id.eq(id))
                        .select_column(RequisitionLine::requisition_id),
                ),
            )
        })
        .when_some(q.from, |query, from| query.filter(Requisition::needed_by.ge(from)))
        .when_some(q.to, |query, to| query.filter(Requisition::needed_by.le(to)))
        .when_some(search_term(q.search.as_deref()), |query, term| {
            query.filter(Requisition::number.contains(term))
        });

    let grouping = Grouping::of(q.group_by.as_deref());
    let mut ordered = match grouping {
        Grouping::State => filtered.clone().order_by(state_position()),
        Grouping::None => filtered.clone(),
    };
    // 0.2.0 has no `nulls last`: requisitions without a needed-by date sort after the others.
    let no_needed_by = || Requisition::needed_by.is_null().into_expr();
    ordered = match q.sort.as_deref() {
        Some("number") => ordered.order_by(Requisition::number.asc()),
        Some("-number") => ordered.order_by(Requisition::number.desc()),
        Some("created") => ordered
            .order_by(Requisition::created_at.asc())
            .order_by(Requisition::id.asc()),
        Some("needed") => ordered.order_by(no_needed_by()).order_by(Requisition::needed_by.asc()),
        Some("-needed") => ordered.order_by(no_needed_by()).order_by(Requisition::needed_by.desc()),
        // Newest first: the tie-breakers below.
        _ => ordered,
    };

    RequisitionList {
        filtered,
        ordered: ordered
            .order_by(Requisition::created_at.desc())
            .order_by(Requisition::id.desc()),
        grouping,
    }
}

/// The state's place in [`RequisitionState::ALL`] (draft first, cancelled last), for Group by
/// State.
fn state_position() -> Expr {
    let [draft, to_approve, approved, ordered, cancelled] = RequisitionState::ALL.map(RequisitionState::key);
    Expr::from(db::raw!(
        "case requisitions.state when {draft} then 0 when {to_approve} then 1 when {approved} then 2 \
         when {ordered} then 3 when {cancelled} then 4 else 5 end"
    ))
}

/// A PO made from a requisition, as a link (`RequisitionPoLink` in `types/requisitions.ts`).
#[derive(Serialize, Clone)]
pub struct PoLink {
    pub id: i64,
    pub number: String,
}

/// A row of the Requisitions list (`RequisitionListRow` in `types/requisitions.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequisitionRow {
    pub id: i64,
    pub number: String,
    pub state: RequisitionState,
    pub needed_by: Option<Date>,
    /// The purpose (stored as `reason`).
    pub reason: Option<String>,
    /// How many lines it has.
    pub lines: i64,
    /// `None`: an account since removed ("Removed user").
    pub created_by: Option<String>,
    pub created_at: Timestamp,
    /// The POs made from it, oldest first; left out (the key is absent) without
    /// `purchase-orders:view`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purchase_orders: Option<Vec<PoLink>>,
    /// The row's group when the list is grouped: its state key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_key: Option<String>,
}

/// A PO made from one of the page's requisitions: only what its link needs.
#[derive(db::FromRow)]
struct RequisitionPo {
    requisition_id: i64,
    id: i64,
    number: String,
}

/// What the rows need besides the requisitions: line counts, POs and creator names. The list and
/// its export both read their rows from here.
pub struct Rows {
    grouping: Grouping,
    lines: HashMap<i64, i64>,
    /// Requisition id → its POs, oldest first; `None` without `purchase-orders:view`.
    orders: Option<HashMap<i64, Vec<PoLink>>>,
    users: HashMap<i64, String>,
}

impl Rows {
    /// `sees_orders`: the viewer holds `purchase-orders:view`, so rows carry their POs.
    pub async fn load(
        company: &Company,
        grouping: Grouping,
        requisitions: &[Requisition],
        sees_orders: bool,
    ) -> laravel::Result<Self> {
        let ids: Vec<i64> = requisitions.iter().map(|requisition| requisition.id).collect();
        let counts: Vec<GroupCount<i64>> = RequisitionLine::query()
            .filter(RequisitionLine::company_id.eq(company.id) & RequisitionLine::requisition_id.is_in(ids.clone()))
            .select_column(RequisitionLine::requisition_id)
            .select((
                RequisitionLine::requisition_id.expr().alias("key"),
                col("*").count().alias("count"),
            ))
            .group_by([RequisitionLine::requisition_id])
            .get()
            .await?;
        let orders = if sees_orders {
            let mut orders: HashMap<i64, Vec<PoLink>> = HashMap::new();
            let found: Vec<RequisitionPo> = PurchaseOrder::query()
                .filter(PurchaseOrder::company_id.eq(company.id) & PurchaseOrder::requisition_id.is_in(ids))
                .order_by(PurchaseOrder::id)
                .select_column(PurchaseOrder::id)
                .select((
                    PurchaseOrder::requisition_id.expr().alias("requisition_id"),
                    PurchaseOrder::id.expr().alias("id"),
                    PurchaseOrder::number.expr().alias("number"),
                ))
                .get()
                .await?;
            for order in found {
                orders.entry(order.requisition_id).or_default().push(PoLink {
                    id: order.id,
                    number: order.number,
                });
            }
            Some(orders)
        } else {
            None
        };
        let user_ids: Vec<i64> = requisitions
            .iter()
            .filter_map(|requisition| requisition.created_by)
            .collect();
        Ok(Rows {
            grouping,
            lines: counts.into_iter().map(|row| (row.key, row.count)).collect(),
            orders,
            users: User::query()
                .filter(User::id.is_in(user_ids))
                .get()
                .await?
                .into_iter()
                .map(|user| (user.id, user.name))
                .collect(),
        })
    }

    pub fn row(&self, requisition: Requisition) -> RequisitionRow {
        RequisitionRow {
            group_key: self.grouping.key_of(&requisition),
            lines: self.lines.get(&requisition.id).copied().unwrap_or(0),
            purchase_orders: self
                .orders
                .as_ref()
                .map(|orders| orders.get(&requisition.id).cloned().unwrap_or_default()),
            created_by: requisition.created_by.and_then(|id| self.users.get(&id).cloned()),
            id: requisition.id,
            number: requisition.number,
            state: requisition.state,
            needed_by: requisition.needed_by,
            reason: requisition.reason,
            created_at: requisition.created_at,
        }
    }
}

/// The Group by headers for this page, counted on the same filters across every page.
pub async fn group_headers(list: &RequisitionList, page_keys: Vec<String>) -> laravel::Result<Vec<GroupHeader>> {
    match list.grouping {
        Grouping::None => Ok(Vec::new()),
        Grouping::State => {
            let counts: Vec<GroupCount<RequisitionState>> = list
                .filtered
                .clone()
                .select_column(Requisition::state)
                .select((Requisition::state.expr().alias("key"), col("*").count().alias("count")))
                .group_by([Requisition::state])
                .get()
                .await?;
            let counts = counts
                .into_iter()
                .map(|row| (row.key.key().to_owned(), row.count))
                .collect();
            Ok(headers(page_keys, &counts, |key| {
                RequisitionState::from_key(key).map_or_else(|| key.to_owned(), |state| state.label().to_owned())
            }))
        }
    }
}

/// The list's filters in words, for the export's history entry: `Search "REQ26"; State Approved;
/// Product [BOLT-M8] Hex bolt M8; Needed from 2026-12-01; Needed until 2026-12-31; To approve;
/// grouped by State; sorted by Needed by (earliest first)`, or `No filters`.
pub async fn describe(q: &RequisitionListQuery) -> laravel::Result<String> {
    let mut parts = Vec::new();
    if let Some(term) = search_term(q.search.as_deref()) {
        parts.push(format!("Search \"{term}\""));
    }
    if let Some(state) = q.state {
        parts.push(format!("State {}", state.label()));
    }
    if let Some(product) = product_filter(q.product).await? {
        parts.push(format!("Product {}", product.label));
    }
    if let Some(from) = q.from {
        parts.push(format!("Needed from {from}"));
    }
    if let Some(to) = q.to {
        parts.push(format!("Needed until {to}"));
    }
    if q.to_approve.is_some() {
        parts.push("To approve".to_owned());
    }
    if q.waiting_for_me.is_some() {
        parts.push("Waiting for me".to_owned());
    }
    if Grouping::of(q.group_by.as_deref()) == Grouping::State {
        parts.push("grouped by State".to_owned());
    }
    let sort = match q.sort.as_deref() {
        Some("number") => Some("Number (A–Z)"),
        Some("-number") => Some("Number (Z–A)"),
        Some("created") => Some("Created (oldest first)"),
        Some("-created") => Some("Created (newest first)"),
        Some("needed") => Some("Needed by (earliest first)"),
        Some("-needed") => Some("Needed by (latest first)"),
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
