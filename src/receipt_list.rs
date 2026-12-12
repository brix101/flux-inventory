//! Purchase → Receipts: its query struct, the query the page, its export and the receipt page's
//! arrows share, its rows, Group by headers and its filters in words.

use std::collections::HashMap;

use laravel::db::{self, Expr, col};
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::export;
use crate::list::{GroupCount, GroupHeader, group_key, headers, search_term};
use crate::models::{Company, Location, Partner, Product, PurchaseOrder, Receipt, ReceiptLine, User};
use crate::purchase_order_list::FilterOption;
use crate::purchasing::product_label;

/// The list's search, filters, Group by, sort and page size, in the URL.
#[laravel::query]
#[derive(Serialize)]
pub struct ReceiptListQuery {
    /// Receipt number, PO number or supplier name. Cut to [`crate::list::MAX_SEARCH_CHARS`] by
    /// [`search_term`], never dropped.
    pub search: Option<String>,
    pub supplier: Option<i64>,
    pub location: Option<i64>,
    /// Receipts with a line of this product.
    pub product: Option<i64>,
    /// Received on or after this day, in the company's timezone.
    pub from: Option<Date>,
    /// Received on or before this day, in the company's timezone.
    pub to: Option<Date>,
    #[validate(one_of("number", "-number", "received", "-received"))]
    pub sort: Option<String>,
    #[validate(one_of("supplier", "location"))]
    pub group_by: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    pub per_page: Option<u64>,
}

/// The list's Group by, from its `group_by` (anything else was dropped by the query struct).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grouping {
    None,
    Supplier,
    Location,
}

impl Grouping {
    fn of(group_by: Option<&str>) -> Self {
        match group_by {
            Some("supplier") => Grouping::Supplier,
            Some("location") => Grouping::Location,
            _ => Grouping::None,
        }
    }
}

/// This company's receipts matching the list's search and filters.
pub struct ReceiptList {
    company_id: i64,
    /// Filtered, not ordered: the Group by counts start from it.
    pub filtered: db::Builder<Receipt>,
    /// Filtered and in page order: Group by, then the sort, then newest first.
    pub ordered: db::Builder<Receipt>,
    pub grouping: Grouping,
}

/// The start of `date` in the company's timezone (UTC when it can't be read, as the export names
/// it); `None` for a day the calendar can't hold, which means no limit on that side.
fn start_of(company: &Company, date: Date) -> Option<Timestamp> {
    Some(
        date.at(0, 0, 0, 0)
            .to_zoned_datetime(export::timezone(company))
            .ok()?
            .timestamp(),
    )
}

/// This company's POs matching `condition`, as a subquery of their ids.
fn orders_where(company_id: i64, condition: db::Condition) -> db::Builder {
    PurchaseOrder::query()
        .filter(PurchaseOrder::company_id.eq(company_id) & condition)
        .select_column(PurchaseOrder::id)
}

/// The list's receipts in page order, only this company's: the page pages through it, the export
/// reads it whole and the receipt page plucks its ids for the arrows.
pub fn query(company: &Company, q: &ReceiptListQuery) -> ReceiptList {
    let company_id = company.id;
    let from = q.from.and_then(|date| start_of(company, date));
    let until =
        q.to.and_then(|date| date.tomorrow().ok())
            .and_then(|date| start_of(company, date));

    let filtered = Receipt::query()
        .filter(Receipt::company_id.eq(company_id))
        .when_some(q.supplier, |query, id| {
            query.filter(Receipt::purchase_order_id.is_in(orders_where(company_id, PurchaseOrder::supplier_id.eq(id))))
        })
        .when_some(q.location, |query, id| query.filter(Receipt::location_id.eq(id)))
        .when_some(q.product, |query, id| {
            query.filter(
                Receipt::id.is_in(
                    ReceiptLine::query()
                        .filter(ReceiptLine::company_id.eq(company_id) & ReceiptLine::product_id.eq(id))
                        .select_column(ReceiptLine::receipt_id),
                ),
            )
        })
        .when_some(from, |query, from| query.filter(Receipt::received_at.ge(from)))
        .when_some(until, |query, until| query.filter(Receipt::received_at.lt(until)))
        .when_some(search_term(q.search.as_deref()), |query, term| {
            let suppliers = Partner::query()
                .filter(Partner::name.contains(term))
                .select_column(Partner::id);
            let orders = orders_where(
                company_id,
                PurchaseOrder::number.contains(term) | PurchaseOrder::supplier_id.is_in(suppliers),
            );
            query.filter(Receipt::number.contains(term) | Receipt::purchase_order_id.is_in(orders))
        });

    let grouping = Grouping::of(q.group_by.as_deref());
    let mut ordered = match grouping {
        Grouping::Supplier => filtered
            .clone()
            .order_by(Expr::from(db::raw!(
                "(select p.name from purchase_orders o join partners p on p.id = o.supplier_id \
                 where o.id = receipts.purchase_order_id)"
            )))
            .order_by(supplier_id_of_row()),
        Grouping::Location => filtered
            .clone()
            .order_by(Expr::from(db::raw!(
                "(select w.code || '/' || l.name from locations l join warehouses w on w.id = l.warehouse_id \
                 where l.id = receipts.location_id)"
            )))
            .order_by(Receipt::location_id),
        Grouping::None => filtered.clone(),
    };
    ordered = match q.sort.as_deref() {
        Some("number") => ordered.order_by(Receipt::number.asc()),
        Some("-number") => ordered.order_by(Receipt::number.desc()),
        Some("received") => ordered.order_by(Receipt::received_at.asc()).order_by(Receipt::id.asc()),
        _ => ordered
            .order_by(Receipt::received_at.desc())
            .order_by(Receipt::id.desc()),
    };

    ReceiptList {
        company_id,
        filtered,
        ordered,
        grouping,
    }
}

/// The receipt's supplier id, read through its PO, for ordering and counting by supplier.
fn supplier_id_of_row() -> Expr {
    Expr::from(db::raw!(
        "(select o.supplier_id from purchase_orders o where o.id = receipts.purchase_order_id)"
    ))
}

/// A receipt's PO as a link: `{id, number}`.
#[derive(Serialize)]
pub struct OrderLink {
    pub id: i64,
    pub number: String,
}

/// A row of Purchase → Receipts (`ReceiptListRow` in `types/receiving.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptRow {
    pub id: i64,
    pub number: String,
    pub purchase_order: OrderLink,
    pub supplier: String,
    pub received_at: Timestamp,
    /// "WH/Stock".
    pub location: String,
    /// `None`: an account since removed ("Removed user"); every receipt is saved by someone.
    pub received_by: Option<String>,
    /// The row's group when the list is grouped: its supplier or location id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_key: Option<String>,
}

/// What the rows need besides the receipts: their POs and the supplier, location and user names.
/// The list and its export both read their rows from here.
pub struct Rows {
    grouping: Grouping,
    /// PO id → (number, supplier id).
    orders: HashMap<i64, (String, i64)>,
    suppliers: HashMap<i64, String>,
    locations: HashMap<i64, String>,
    users: HashMap<i64, String>,
}

impl Rows {
    pub async fn load(company: &Company, grouping: Grouping, receipts: &[Receipt]) -> laravel::Result<Self> {
        let order_ids: Vec<i64> = receipts.iter().map(|receipt| receipt.purchase_order_id).collect();
        let orders: HashMap<i64, (String, i64)> = PurchaseOrder::query()
            .filter(PurchaseOrder::company_id.eq(company.id) & PurchaseOrder::id.is_in(order_ids))
            .get()
            .await?
            .into_iter()
            .map(|order| (order.id, (order.number, order.supplier_id)))
            .collect();
        let supplier_ids: Vec<i64> = orders.values().map(|(_, supplier_id)| *supplier_id).collect();
        let user_ids: Vec<i64> = receipts.iter().filter_map(|receipt| receipt.received_by).collect();
        Ok(Rows {
            grouping,
            suppliers: Partner::query()
                .filter(Partner::id.is_in(supplier_ids))
                .get()
                .await?
                .into_iter()
                .map(|partner| (partner.id, partner.name))
                .collect(),
            orders,
            locations: Location::full_names(company.id).await?,
            users: User::query()
                .filter(User::id.is_in(user_ids))
                .get()
                .await?
                .into_iter()
                .map(|user| (user.id, user.name))
                .collect(),
        })
    }

    fn supplier_id(&self, receipt: &Receipt) -> Option<i64> {
        self.orders
            .get(&receipt.purchase_order_id)
            .map(|(_, supplier_id)| *supplier_id)
    }

    /// The row's group key: its supplier or location id; `None` when not grouped.
    pub fn key_of(&self, receipt: &Receipt) -> Option<String> {
        match self.grouping {
            Grouping::Supplier => Some(group_key(self.supplier_id(receipt))),
            Grouping::Location => Some(receipt.location_id.to_string()),
            Grouping::None => None,
        }
    }

    /// The Location filter's options: every location of the company, archived ones too (old
    /// receipts name them), by name.
    pub fn location_options(&self) -> Vec<FilterOption> {
        sorted(
            self.locations
                .iter()
                .map(|(id, name)| FilterOption {
                    value: id.to_string(),
                    label: name.clone(),
                })
                .collect(),
        )
    }

    pub fn row(&self, receipt: Receipt) -> ReceiptRow {
        let supplier = self
            .supplier_id(&receipt)
            .map_or_else(String::new, |id| self.supplier(id));
        let number = self.orders.get(&receipt.purchase_order_id).map_or_else(
            || format!("#{}", receipt.purchase_order_id),
            |(number, _)| number.clone(),
        );
        ReceiptRow {
            group_key: self.key_of(&receipt),
            purchase_order: OrderLink {
                id: receipt.purchase_order_id,
                number,
            },
            supplier,
            location: self.location(receipt.location_id),
            received_by: receipt.received_by.and_then(|id| self.users.get(&id).cloned()),
            id: receipt.id,
            number: receipt.number,
            received_at: receipt.received_at,
        }
    }

    fn supplier(&self, id: i64) -> String {
        self.suppliers.get(&id).cloned().unwrap_or_else(|| format!("#{id}"))
    }

    fn location(&self, id: i64) -> String {
        self.locations.get(&id).cloned().unwrap_or_else(|| format!("#{id}"))
    }
}

/// The Group by headers for this page, counted on the same filters across every page.
pub async fn group_headers(
    list: &ReceiptList,
    page_keys: Vec<String>,
    rows: &Rows,
) -> laravel::Result<Vec<GroupHeader>> {
    let page_ids: Vec<i64> = page_keys.iter().filter_map(|key| key.parse().ok()).collect();
    match list.grouping {
        Grouping::None => Ok(Vec::new()),
        Grouping::Supplier => {
            // Counted per PO, then summed by the PO's supplier: a receipt's supplier is its PO's.
            let page_suppliers = || PurchaseOrder::supplier_id.is_in(page_ids.clone());
            let orders: Vec<OrderSupplier> = PurchaseOrder::query()
                .filter(
                    PurchaseOrder::company_id.eq(list.company_id)
                        & page_suppliers()
                        & PurchaseOrder::id.is_in(list.filtered.clone().select_column(Receipt::purchase_order_id)),
                )
                .select_column(PurchaseOrder::id)
                .select((
                    PurchaseOrder::id.expr().alias("id"),
                    PurchaseOrder::supplier_id.expr().alias("supplier_id"),
                ))
                .get()
                .await?;
            let orders: HashMap<i64, i64> = orders.into_iter().map(|order| (order.id, order.supplier_id)).collect();
            let per_order: Vec<GroupCount<i64>> = list
                .filtered
                .clone()
                .filter(Receipt::purchase_order_id.is_in(orders_where(list.company_id, page_suppliers())))
                .select_column(Receipt::purchase_order_id)
                .select((
                    Receipt::purchase_order_id.expr().alias("key"),
                    col("*").count().alias("count"),
                ))
                .group_by([Receipt::purchase_order_id])
                .get()
                .await?;
            let mut counts: HashMap<String, i64> = HashMap::new();
            for row in per_order {
                if let Some(supplier_id) = orders.get(&row.key) {
                    *counts.entry(supplier_id.to_string()).or_default() += row.count;
                }
            }
            Ok(headers(page_keys, &counts, |key| {
                key.parse().map_or_else(|_| key.to_owned(), |id| rows.supplier(id))
            }))
        }
        Grouping::Location => {
            let counts: Vec<GroupCount<i64>> = list
                .filtered
                .clone()
                .filter(Receipt::location_id.is_in(page_ids))
                .select_column(Receipt::location_id)
                .select((
                    Receipt::location_id.expr().alias("key"),
                    col("*").count().alias("count"),
                ))
                .group_by([Receipt::location_id])
                .get()
                .await?;
            let counts = counts.into_iter().map(|row| (row.key.to_string(), row.count)).collect();
            Ok(headers(page_keys, &counts, |key| {
                key.parse().map_or_else(|_| key.to_owned(), |id| rows.location(id))
            }))
        }
    }
}

/// A PO's id and supplier, for summing the Group by counts per supplier.
#[derive(db::FromRow)]
struct OrderSupplier {
    id: i64,
    supplier_id: i64,
}

fn sorted(mut options: Vec<FilterOption>) -> Vec<FilterOption> {
    options.sort_by_key(|option| option.label.to_lowercase());
    options
}

/// The suppliers of this company's receipts (through their POs): the Supplier filter's options
/// and the only names its chip and the export's history entry may show.
fn receipt_suppliers(company: &Company) -> db::Builder<Partner> {
    Partner::query().filter(
        Partner::id.is_in(
            PurchaseOrder::query()
                .filter(
                    PurchaseOrder::company_id.eq(company.id)
                        & PurchaseOrder::id.is_in(
                            Receipt::query()
                                .filter(Receipt::company_id.eq(company.id))
                                .select_column(Receipt::purchase_order_id),
                        ),
                )
                .select_column(PurchaseOrder::supplier_id),
        ),
    )
}

/// A product on this company's receipt lines: only what its "[SKU] Name" label needs.
#[derive(db::FromRow)]
struct ReceivedProduct {
    id: i64,
    sku: String,
    name: String,
}

impl ReceivedProduct {
    fn option(self) -> FilterOption {
        FilterOption {
            value: self.id.to_string(),
            label: product_label(&self.sku, &self.name),
        }
    }
}

/// The products on this company's receipt lines, each once: the Product filter's options and the
/// only products the export's history entry names.
async fn received_products(company: &Company, only: Option<i64>) -> laravel::Result<Vec<ReceivedProduct>> {
    Product::query()
        .filter(
            Product::id.is_in(
                ReceiptLine::query()
                    .filter(ReceiptLine::company_id.eq(company.id))
                    .select_column(ReceiptLine::product_id),
            ),
        )
        .when_some(only, |query, id| query.filter(Product::id.eq(id)))
        .select_column(Product::id)
        .select((
            Product::id.expr().alias("id"),
            Product::sku.expr().alias("sku"),
            Product::name.expr().alias("name"),
        ))
        .get()
        .await
}

/// The Product filter's options: this company's received products as "[SKU] Name", by label.
pub async fn product_options(company: &Company) -> laravel::Result<Vec<FilterOption>> {
    Ok(sorted(
        received_products(company, None)
            .await?
            .into_iter()
            .map(ReceivedProduct::option)
            .collect(),
    ))
}

/// The Supplier filter's options, by name.
pub async fn supplier_options(company: &Company) -> laravel::Result<Vec<FilterOption>> {
    Ok(sorted(
        receipt_suppliers(company)
            .get()
            .await?
            .into_iter()
            .map(|partner| FilterOption {
                value: partner.id.to_string(),
                label: partner.name,
            })
            .collect(),
    ))
}

/// The list's filters in words, for the export's history entry: `Search "RCPT26"; Supplier Acme
/// Supply; Location WH/Stock; Product [BOLT-M8] Hex bolt M8; From 2026-12-01; To 2026-12-31;
/// grouped by Supplier; sorted by Number (A–Z)`, or `No filters`. A supplier or product is named
/// only when it is on one of this company's receipts (any other id stays `#id`).
pub async fn describe(company: &Company, q: &ReceiptListQuery) -> laravel::Result<String> {
    let mut parts = Vec::new();
    if let Some(term) = search_term(q.search.as_deref()) {
        parts.push(format!("Search \"{term}\""));
    }
    if let Some(id) = q.supplier {
        let supplier = receipt_suppliers(company).filter(Partner::id.eq(id)).first().await?;
        parts.push(format!(
            "Supplier {}",
            supplier.map_or_else(|| format!("#{id}"), |partner| partner.name)
        ));
    }
    if let Some(id) = q.location {
        let name = Location::full_names(company.id).await?.remove(&id);
        parts.push(format!("Location {}", name.unwrap_or_else(|| format!("#{id}"))));
    }
    if let Some(id) = q.product {
        let product = received_products(company, Some(id)).await?.pop();
        parts.push(format!(
            "Product {}",
            product.map_or_else(|| format!("#{id}"), |product| product.option().label)
        ));
    }
    if let Some(from) = q.from {
        parts.push(format!("From {from}"));
    }
    if let Some(to) = q.to {
        parts.push(format!("To {to}"));
    }
    match Grouping::of(q.group_by.as_deref()) {
        Grouping::Supplier => parts.push("grouped by Supplier".to_owned()),
        Grouping::Location => parts.push("grouped by Location".to_owned()),
        Grouping::None => {}
    }
    let sort = match q.sort.as_deref() {
        Some("number") => Some("Number (A–Z)"),
        Some("-number") => Some("Number (Z–A)"),
        Some("received") => Some("Received at (oldest first)"),
        Some("-received") => Some("Received at (newest first)"),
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
