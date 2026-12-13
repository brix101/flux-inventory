//! Receipts (Sprint 15): the Receive page for a PO (`create`, `store`; `purchase-orders:receive` and
//! `purchase-orders:view`), the read-only receipt page (`show`; `purchase-orders:view`) and
//! Purchase → Receipts (`index`, its query in `receipt_list`). The receiving itself is
//! `receiving::receive`, which locks the PO and re-checks everything; these handlers check access
//! and read the form. No prices or costs reach either page: warehouse staff receive by quantity.

use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::ValidatesRequest;
use serde::Serialize;

use crate::access::Permission;
use crate::export::MAX_ROWS;
use crate::list::{self, page_size};
use crate::models::{
    Company, CompanyPolicy, Location, Partner, Product, ProductType, PurchaseOrder, PurchaseOrderLine, Receipt,
    ReceiptLine, Unit, User,
};
use crate::purchasing;
use crate::receipt_list::{self, ReceiptListQuery};
use crate::receiving::{self, ReceiveInput, SeenReceived};

/// Purchase → Receipts (`purchase-orders:view`): this company's receipts, newest first.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<ReceiptListQuery>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await?;

    let list = receipt_list::query(&company, &filters);
    let page = list
        .ordered
        .clone()
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1);
    let rows = receipt_list::Rows::load(&company, list.grouping, page.items()).await?;
    let page_keys: Vec<String> = page.items().iter().filter_map(|receipt| rows.key_of(receipt)).collect();
    let groups = receipt_list::group_headers(&list, page_keys, &rows).await?;
    let locations = rows.location_options();
    let product_filter = list::product_filter(filters.product).await?;

    let receipts = page
        .appends(&filters)
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/receipts", company.code))
        .map(|receipt| rows.row(receipt));

    Ok(inertia::render(
        "receipts/Index",
        props! {
            "receipts" => receipts,
            "groups" => groups,
            "filters" => filters,
            "suppliers" => receipt_list::supplier_options(&company).await?,
            "locations" => locations,
            "productFilter" => product_filter,
            "company" => company,
        },
    ))
}

/// The Receive form. Lines come in the page's order, every line of the PO, so an error on
/// `lines.{i}.quantity` points at the page's row `i`; an empty or 0 quantity skips the line. The
/// engine checks the reference's length, the lines and the location again under the PO's lock.
#[laravel::input]
pub struct ReceiptForm {
    #[validate(required, label = "location")]
    location_id: i64,
    #[validate(max_length(64), label = "supplier's reference")]
    supplier_reference: Option<String>,
    #[validate(max_length(5000))]
    notes: Option<String>,
    #[validate(bail, max_items(200))]
    lines: Option<Vec<ReceiptLineForm>>,
}

/// One line of the Receive form: the PO line, how much of it came, in its unit, and how much the
/// page showed as already received (`receiving::receive_from_page` refuses a stale page).
#[laravel::input]
pub struct ReceiptLineForm {
    #[validate(required)]
    id: i64,
    #[validate(decimal(0, 3), min_value(0), max_value(99999999999))]
    quantity: Option<Decimal>,
    #[validate(required, decimal(0, 3), min_value(0), max_value(99999999999))]
    received: Decimal,
}

/// Receiving needs `purchase-orders:view` and `purchase-orders:receive`, refused before the form is
/// read.
impl ValidatesRequest for ReceiptForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        may_receive(&user, &company).await
    }
}

/// Receiving needs both `purchase-orders:view` and `purchase-orders:receive`.
async fn may_receive(user: &User, company: &Company) -> laravel::Result<bool> {
    for permission in [Permission::PurchaseOrdersView, Permission::PurchaseOrdersReceive] {
        if !user.can(CompanyPolicy::allows, (company, &permission)).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The PO the Receive page receives against (`ReceiveOrder` in `types/receiving.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReceiveOrder {
    id: i64,
    number: String,
    supplier: String,
    lines: Vec<ReceiveLine>,
}

/// One PO line on the Receive page (`ReceiveLine`): quantities in the line's unit, no prices.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReceiveLine {
    id: i64,
    product: String,
    is_service: bool,
    ordered: Decimal,
    received: Decimal,
    /// Ordered − received, never below 0.
    remaining: Decimal,
    /// `purchasing::receipt_cap`: the most the line may have received in all (the hint's title).
    maximum: Decimal,
    /// Maximum − received, never below 0: the most this receipt may take ("Up to 2 kg").
    receivable: Decimal,
    unit_name: String,
}

/// An active location of the company (`ReceiveLocation`).
#[derive(Serialize)]
struct ReceiveLocation {
    id: i64,
    name: String,
}

/// The receipt page's receipt (`ReceiptPageReceipt`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptDetail {
    id: i64,
    number: String,
    purchase_order: OrderLink,
    supplier: String,
    location: String,
    received_at: Timestamp,
    received_by: Option<String>,
    supplier_reference: Option<String>,
    notes: Option<String>,
    lines: Vec<ReceiptDetailLine>,
}

#[derive(Serialize)]
struct OrderLink {
    id: i64,
    number: String,
}

/// One received line (`ReceiptPageLine`): no unit cost.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptDetailLine {
    id: i64,
    product: String,
    quantity: Decimal,
    unit_name: String,
    stock_quantity: Option<Decimal>,
    stock_unit_name: Option<String>,
}

fn product_label(product: &Product) -> String {
    purchasing::product_label(&product.sku, &product.name)
}

async fn products_by_id(ids: impl IntoIterator<Item = i64>) -> laravel::Result<HashMap<i64, Product>> {
    Ok(Product::query()
        .filter(Product::id.is_in(ids.into_iter().collect::<Vec<_>>()))
        .get()
        .await?
        .into_iter()
        .map(|product| (product.id, product))
        .collect())
}

async fn unit_names(ids: impl IntoIterator<Item = i64>) -> laravel::Result<HashMap<i64, String>> {
    Ok(Unit::query()
        .filter(Unit::id.is_in(ids.into_iter().collect::<Vec<_>>()))
        .get()
        .await?
        .into_iter()
        .map(|unit| (unit.id, unit.name))
        .collect())
}

impl ReceiveOrder {
    async fn load(company: &Company, order: &PurchaseOrder) -> laravel::Result<Self> {
        let lines = PurchaseOrderLine::query()
            .filter(PurchaseOrderLine::purchase_order_id.eq(order.id) & PurchaseOrderLine::company_id.eq(company.id))
            .order_by(PurchaseOrderLine::position)
            .get()
            .await?;
        let products = products_by_id(lines.iter().map(|line| line.product_id)).await?;
        let units = unit_names(lines.iter().map(|line| line.unit_id)).await?;
        let supplier = Partner::find_or_fail(order.supplier_id).await?;
        let zero = Decimal::default();
        let at_least_zero = |value: Decimal| if value < zero { zero.clone() } else { value };

        Ok(ReceiveOrder {
            id: order.id,
            number: order.number.clone(),
            supplier: supplier.name,
            lines: lines
                .into_iter()
                .map(|line| {
                    let product = products.get(&line.product_id);
                    let maximum = purchasing::receipt_cap(&line.quantity, &company.receipt_tolerance);
                    ReceiveLine {
                        id: line.id,
                        product: product.map_or_else(|| format!("#{}", line.product_id), product_label),
                        is_service: product.is_some_and(|product| product.product_type == ProductType::Service),
                        remaining: at_least_zero(&line.quantity - &line.received_quantity).with_scale(3),
                        receivable: at_least_zero(&maximum - &line.received_quantity).with_scale(3),
                        maximum: maximum.with_scale(3),
                        ordered: line.quantity.with_scale(3),
                        received: line.received_quantity.with_scale(3),
                        unit_name: units.get(&line.unit_id).cloned().unwrap_or_default(),
                    }
                })
                .collect(),
        })
    }
}

/// The company's active locations, "WH/Shelf A", by name, and the one the page starts on: the
/// main location, else the first.
async fn active_locations(company: &Company) -> laravel::Result<(Vec<ReceiveLocation>, Option<i64>)> {
    let locations = Location::query()
        .filter(Location::company_id.eq(company.id) & Location::active.eq(true))
        .get()
        .await?;
    let main = locations
        .iter()
        .find(|location| location.is_main)
        .map(|location| location.id);
    let mut names = Location::names_of(&locations).await?;
    let mut options: Vec<ReceiveLocation> = locations
        .into_iter()
        .map(|location| ReceiveLocation {
            name: names.remove(&location.id).unwrap_or_default(),
            id: location.id,
        })
        .collect();
    options.sort_by(|a, b| a.name.cmp(&b.name));
    let default = main.or_else(|| options.first().map(|location| location.id));
    Ok((options, default))
}

/// The Receive page (`purchase-orders:receive` and `purchase-orders:view`). A PO that can't be
/// received (a draft, waiting, received or cancelled) goes back to its page with the reason.
pub async fn create(
    user: Authenticated<User>,
    company: Company,
    purchase_order: PurchaseOrder,
) -> laravel::Result<Response> {
    authorize_receive(&user, &company).await?;
    if let Some(reason) = receiving::refusal(&purchase_order) {
        inertia::flash("error", reason)?;
        return Ok(Redirect::to(order_url(&company, &purchase_order)).into_response());
    }

    let (locations, default_location_id) = active_locations(&company).await?;
    Ok(inertia::render(
        "receipts/Form",
        props! {
            "order" => ReceiveOrder::load(&company, &purchase_order).await?,
            "locations" => locations,
            "defaultLocationId" => default_location_id,
            "company" => company,
        },
    )
    .into_response())
}

/// Receives against the PO through `receiving::receive`, then opens the new receipt.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    purchase_order: PurchaseOrder,
    Valid(form): Valid<ReceiptForm>,
) -> laravel::Result<Redirect> {
    authorize_receive(&user, &company).await?;
    let lines = form.lines.unwrap_or_default();
    let seen: SeenReceived = lines.iter().map(|line| (line.id, line.received.clone())).collect();
    let input = ReceiveInput {
        location_id: form.location_id,
        supplier_reference: form.supplier_reference,
        notes: form.notes,
        lines: lines
            .into_iter()
            .map(|line| (line.id, line.quantity.unwrap_or_default()))
            .collect(),
    };
    // Boxed: the receive is too deep for a 2 MB stack in debug builds.
    let receipt = Box::pin(receiving::receive_from_page(&company, purchase_order.id, input, &seen)).await?;

    inertia::flash(
        "toast",
        format!("Receipt {} saved for {}.", receipt.number, purchase_order.number),
    )?;
    Ok(Redirect::to(format!("/{}/receipts/{}", company.code, receipt.id)))
}

/// The read-only receipt page (`purchase-orders:view`). `filters` are the query of the list it was
/// opened from (none: the default list), for the previous/next arrows.
pub async fn show(
    user: Authenticated<User>,
    company: Company,
    receipt: Receipt,
    Query(filters): Query<ReceiptListQuery>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await?;

    let list_company = company.clone();
    let receipt_id = receipt.id;
    let neighbours = async move || -> laravel::Result<Option<list::Neighbours>> {
        let ids: Vec<i64> = receipt_list::query(&list_company, &filters)
            .ordered
            .limit(MAX_ROWS as u64 + 1)
            .pluck(Receipt::id)
            .await?;
        Ok(list::neighbours(&ids, receipt_id, page_size(filters.per_page)))
    };

    Ok(inertia::render(
        "receipts/Show",
        props! {
            "neighbours" => inertia::defer(neighbours).group("neighbours").rescue(),
            "receipt" => ReceiptDetail::load(&company, receipt).await?,
            "company" => company,
        },
    ))
}

impl ReceiptDetail {
    async fn load(company: &Company, receipt: Receipt) -> laravel::Result<Self> {
        let order = PurchaseOrder::query()
            .filter(PurchaseOrder::id.eq(receipt.purchase_order_id) & PurchaseOrder::company_id.eq(company.id))
            .first_or_fail()
            .await?;
        let supplier = Partner::find_or_fail(order.supplier_id).await?;
        let location = Location::query()
            .filter(Location::id.eq(receipt.location_id) & Location::company_id.eq(company.id))
            .first_or_fail()
            .await?
            .display_name()
            .await?;
        let received_by = match receipt.received_by {
            Some(id) => User::find(id).await?.map(|user| user.name),
            None => None,
        };
        let lines = ReceiptLine::query()
            .filter(ReceiptLine::receipt_id.eq(receipt.id) & ReceiptLine::company_id.eq(company.id))
            .order_by(ReceiptLine::id)
            .get()
            .await?;
        let products = products_by_id(lines.iter().map(|line| line.product_id)).await?;
        let units = unit_names(
            lines
                .iter()
                .map(|line| line.unit_id)
                .chain(products.values().map(|product| product.stock_unit_id)),
        )
        .await?;

        Ok(ReceiptDetail {
            lines: lines
                .into_iter()
                .map(|line| {
                    let product = products.get(&line.product_id);
                    let stock_unit_name = line
                        .stock_quantity
                        .as_ref()
                        .and(product)
                        .and_then(|product| units.get(&product.stock_unit_id).cloned());
                    ReceiptDetailLine {
                        id: line.id,
                        product: product.map_or_else(|| format!("#{}", line.product_id), product_label),
                        quantity: line.quantity.with_scale(3),
                        unit_name: units.get(&line.unit_id).cloned().unwrap_or_default(),
                        stock_quantity: line.stock_quantity.map(|quantity| quantity.with_scale(3)),
                        stock_unit_name,
                    }
                })
                .collect(),
            id: receipt.id,
            number: receipt.number,
            purchase_order: OrderLink {
                id: order.id,
                number: order.number,
            },
            supplier: supplier.name,
            location,
            received_at: receipt.received_at,
            received_by,
            supplier_reference: receipt.supplier_reference,
            notes: receipt.notes,
        })
    }
}

async fn authorize_receive(user: &User, company: &Company) -> laravel::Result<()> {
    if !may_receive(user, company).await? {
        return Err(laravel::abort(403));
    }
    Ok(())
}

fn order_url(company: &Company, order: &PurchaseOrder) -> String {
    format!("/{}/purchase-orders/{}", company.code, order.id)
}
