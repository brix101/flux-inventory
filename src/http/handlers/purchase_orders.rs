//! The purchase order page: create a PO, open it, and save its supplier, expected date, notes and
//! lines. Cancel is `purchase_order_cancellations`; the line fill-in and the live totals are
//! `purchase_order_line_defaults` and `purchase_order_totals` (JSON). There is no delete: a number
//! never disappears (decided 2026-12-10).
//!
//! Every save locks the PO row first and re-checks its state under the lock, then the supplier and
//! the lines' products `FOR SHARE` in id order (so a product's type and stock unit can't change
//! while its line is written, as with stock moves). `numbering::next` runs in the same
//! transaction; nothing locks the company row.

use std::collections::{BTreeSet, HashMap};

use laravel::auth::Authenticated;
use laravel::db::Json;
use laravel::http::Method;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use laravel::validation::{InvalidInput, ValidatesRequest, invalid};
use serde::Serialize;

use crate::access::Permission;
use crate::approvals;
use crate::audit;
use crate::export::MAX_ROWS;
use crate::list::{self, page_size};
use crate::models::{
    Company, CompanyPolicy, Partner, PoState, Product, PurchaseOrder, PurchaseOrderLine, Receipt, Unit, User,
};
use crate::notes;
use crate::numbering;
use crate::purchase_order_list::{self, PurchaseOrderListQuery};
use crate::purchasing;
use crate::records::{RecordType, Target};

/// Line totals and PO totals are `NUMERIC(14,2)`: they stay below 10^12.
const AMOUNT_LIMIT: i64 = 1_000_000_000_000;

/// Whether an amount fits a `NUMERIC(14,2)` column.
pub(crate) fn amount_fits(amount: &Decimal) -> bool {
    *amount < Decimal::from(AMOUNT_LIMIT)
}

/// The PO form. Create sends everything; a draft's Save sends everything; an approved PO's Save
/// sends only the expected date and notes (its supplier and lines are locked, so sending them is
/// refused).
#[laravel::input]
pub struct PurchaseOrderForm {
    #[validate(label = "supplier")]
    supplier_id: Option<i64>,
    #[validate(date, label = "expected date")]
    expected_date: Option<Date>,
    #[validate(max_length(2000))]
    notes: Option<String>,
    #[validate(bail, max_items(200))]
    lines: Option<Vec<LineForm>>,
}

/// One line as the page sends it. Totals are never read: the server calculates them.
#[laravel::input]
pub struct LineForm {
    /// A line of this PO, or none for a new line.
    id: Option<i64>,
    #[validate(required, label = "product")]
    product_id: i64,
    /// Optional: absent or blank, a new line (or one given another product) takes the product's
    /// name and a saved line keeps its own. The page no longer sends it.
    #[validate(max_length(255))]
    description: Option<String>,
    /// In `unit_id`; at most 3 decimals and below 10^11.
    #[validate(required, decimal(0, 3), min_value(0), max_value(99999999999))]
    quantity: Decimal,
    #[validate(required, label = "unit")]
    unit_id: i64,
    /// Per `unit_id`, in the company's currency; at most 4 decimals and below 10^10.
    #[validate(required, decimal(0, 4), min_value(0), max_value(9999999999), label = "unit price")]
    unit_price: Decimal,
}

/// Creating needs `purchase-orders:create`, saving `purchase-orders:edit`; refused before the form
/// is read.
impl ValidatesRequest for PurchaseOrderForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        let permission = if request.method() == Method::POST {
            Permission::PurchaseOrdersCreate
        } else {
            Permission::PurchaseOrdersEdit
        };
        user.can(CompanyPolicy::allows, (&company, &permission)).await
    }
}

/// A record picker's chosen record: `{value, label}`.
#[derive(Serialize)]
struct Named {
    value: i64,
    label: String,
}

/// A PO as its page shows it (`PoPageOrder` in `types/purchasing.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderDetail {
    id: i64,
    number: String,
    supplier: Named,
    state: PoState,
    expected_date: Option<Date>,
    notes: Option<String>,
    untaxed_total: Decimal,
    total: Decimal,
    created_by: Option<String>,
    created_at: Timestamp,
    approved_at: Option<Timestamp>,
    cancelled_by: Option<String>,
    cancelled_at: Option<Timestamp>,
    cancel_reason: Option<String>,
    /// Days past the company-local expected date ("Late by 3 days"); `None` when not late.
    late_days: Option<i64>,
    /// No backorder (Sprint 15): who closed it, and when.
    closed_by: Option<String>,
    closed_at: Option<Timestamp>,
    /// Approved at some point and not cancelled: the lines show the Received column.
    received: bool,
    /// Its receipts, oldest first (the Receipts fact).
    receipts: Vec<ReceiptLink>,
    /// What No backorder would give up, line by line; empty unless partially received.
    backorder: Vec<BackorderLine>,
    lines: Vec<LineDetail>,
}

/// A receipt as the PO page links it (`ReceiptLink` in `types/receiving.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptLink {
    id: i64,
    number: String,
    received_at: Timestamp,
}

/// What is still to come on a line, in its own unit: "4 Box of 100 Hex bolt M8" (`PoBackorderLine`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BackorderLine {
    product: String,
    quantity: Decimal,
    unit_name: String,
}

/// One line as the page shows it (`PoPageLine`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LineDetail {
    id: i64,
    position: i32,
    product: Named,
    description: String,
    supplier_code: Option<String>,
    quantity: Decimal,
    unit_id: i64,
    unit_category_id: i64,
    unit_price: Decimal,
    line_total: Decimal,
    received_quantity: Decimal,
}

impl OrderDetail {
    async fn load(company: &Company, order: PurchaseOrder) -> laravel::Result<Self> {
        let late_days = purchasing::late_days(company, &order);
        let lines = lines_of(order.id).await?;
        let product_ids: Vec<i64> = lines.iter().map(|line| line.product_id).collect();
        let products: HashMap<i64, String> = Product::query()
            .filter(Product::id.is_in(product_ids))
            .get()
            .await?
            .into_iter()
            .map(|product| (product.id, purchasing::product_label(&product.sku, &product.name)))
            .collect();
        let backorder = backorder_of(&order, &lines).await?;
        let receipts = Receipt::query()
            .filter(Receipt::purchase_order_id.eq(order.id) & Receipt::company_id.eq(order.company_id))
            .order_by(Receipt::received_at)
            .order_by(Receipt::id)
            .get()
            .await?
            .into_iter()
            .map(|receipt| ReceiptLink {
                id: receipt.id,
                number: receipt.number,
                received_at: receipt.received_at,
            })
            .collect();
        let supplier = Partner::find_or_fail(order.supplier_id).await?;
        let user_ids: Vec<i64> = [order.created_by, order.cancelled_by, order.closed_by]
            .into_iter()
            .flatten()
            .collect();
        let users: HashMap<i64, String> = User::query()
            .filter(User::id.is_in(user_ids))
            .get()
            .await?
            .into_iter()
            .map(|user| (user.id, user.name))
            .collect();
        let name_of = |id: Option<i64>| id.and_then(|id| users.get(&id).cloned());

        Ok(OrderDetail {
            lines: lines
                .into_iter()
                .map(|line| LineDetail {
                    product: Named {
                        value: line.product_id,
                        label: products
                            .get(&line.product_id)
                            .cloned()
                            .unwrap_or_else(|| format!("#{}", line.product_id)),
                    },
                    id: line.id,
                    position: line.position,
                    description: line.description,
                    supplier_code: line.supplier_code,
                    quantity: line.quantity.with_scale(3),
                    unit_id: line.unit_id,
                    unit_category_id: line.unit_category_id,
                    unit_price: line.unit_price.with_scale(4),
                    line_total: line.line_total.with_scale(2),
                    received_quantity: line.received_quantity.with_scale(3),
                })
                .collect(),
            supplier: Named {
                value: supplier.id,
                label: supplier.name,
            },
            created_by: name_of(order.created_by),
            cancelled_by: name_of(order.cancelled_by),
            closed_by: name_of(order.closed_by),
            id: order.id,
            number: order.number,
            state: order.state,
            expected_date: order.expected_date,
            notes: order.notes,
            untaxed_total: order.untaxed_total.with_scale(2),
            total: order.total.with_scale(2),
            created_at: order.created_at,
            approved_at: order.approved_at,
            cancelled_at: order.cancelled_at,
            cancel_reason: order.cancel_reason,
            late_days,
            closed_at: order.closed_at,
            received: PoState::APPROVED.contains(&order.state),
            receipts,
            backorder,
        })
    }
}

/// What is left to come on a partially received PO, in each line's unit, named by the line's stored
/// product name as `po.closed` names it: what No backorder's confirm lists. Nothing in any other state.
async fn backorder_of(order: &PurchaseOrder, lines: &[PurchaseOrderLine]) -> laravel::Result<Vec<BackorderLine>> {
    if order.state != PoState::PartiallyReceived {
        return Ok(Vec::new());
    }
    let short: Vec<&PurchaseOrderLine> = lines
        .iter()
        .filter(|line| line.received_quantity < line.quantity)
        .collect();
    let unit_ids: Vec<i64> = short.iter().map(|line| line.unit_id).collect();
    let units: HashMap<i64, String> = Unit::query()
        .filter(Unit::id.is_in(unit_ids))
        .get()
        .await?
        .into_iter()
        .map(|unit| (unit.id, unit.name))
        .collect();
    Ok(short
        .into_iter()
        .map(|line| BackorderLine {
            product: line.description.clone(),
            quantity: (&line.quantity - &line.received_quantity).with_scale(3),
            unit_name: units.get(&line.unit_id).cloned().unwrap_or_default(),
        })
        .collect())
}

/// A unit for the lines' unit pickers, which offer the units of the product's category.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UnitChoice {
    id: i64,
    name: String,
    unit_category_id: i64,
}

async fn unit_choices() -> laravel::Result<Vec<UnitChoice>> {
    Ok(Unit::query()
        .order_by(Unit::unit_category_id)
        .order_by(Unit::factor)
        .order_by(Unit::name)
        .get()
        .await?
        .into_iter()
        .map(|unit| UnitChoice {
            id: unit.id,
            name: unit.name,
            unit_category_id: unit.unit_category_id,
        })
        .collect())
}

#[derive(Serialize)]
struct Abilities {
    create: bool,
    edit: bool,
    cancel: bool,
    /// Receive (`purchase-orders:receive`), on an approved or partially received PO.
    receive: bool,
}

async fn abilities(user: &User, company: &Company, order: Option<&PurchaseOrder>) -> laravel::Result<Abilities> {
    let can = async |permission: Permission| user.can(CompanyPolicy::allows, (company, &permission)).await;
    let receivable = order.is_some_and(|order| PoState::OPEN_FOR_RECEIPT.contains(&order.state));
    Ok(Abilities {
        create: can(Permission::PurchaseOrdersCreate).await?,
        edit: can(Permission::PurchaseOrdersEdit).await?,
        cancel: can(Permission::PurchaseOrdersCancel).await?,
        receive: receivable && can(Permission::PurchaseOrdersReceive).await?,
    })
}

/// The new PO page (`purchase-orders:create`). The number comes on create.
pub async fn create(user: Authenticated<User>, company: Company) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersCreate))
        .await?;

    Ok(inertia::render(
        "purchase-orders/Form",
        props! {
            "order" => None::<OrderDetail>,
            "approval" => None::<approvals::Bar>,
            "units" => unit_choices().await?,
            "can" => abilities(&user, &company, None).await?,
            "company" => company,
        },
    ))
}

/// Creates a draft PO with the next `PO` number. An empty expected date becomes today (the
/// company's) + the longest lead time of the lines' supplier prices.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<PurchaseOrderForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersCreate))
        .await?;
    let Some(supplier_id) = form.supplier_id else {
        invalid!(supplier_id => "Pick a supplier.");
    };
    check_notes(&form)?;
    let lines = form.lines.as_deref().unwrap_or_default();

    let mut number = None;
    let saved = audit::transaction(async || {
        lock_supplier(&company, supplier_id, None).await?;
        let checked = check_lines(&company, supplier_id, None, lines, &[]).await?;
        let expected_date = match form.expected_date {
            Some(date) => Some(date),
            None => {
                let product_ids: Vec<i64> = checked.lines.iter().map(|line| line.product.id).collect();
                purchasing::expected_date(&company, supplier_id, &product_ids).await?
            }
        };
        let given = number.insert(numbering::next(&company, PurchaseOrder::NUMBER_CODE).await?);
        let order = create!(PurchaseOrder {
            company_id: company.id,
            number: given.as_str(),
            supplier_id: supplier_id,
            expected_date: expected_date,
            notes: form.notes.as_deref(),
            untaxed_total: checked.totals.untaxed_total.clone(),
            total: checked.totals.total.clone(),
            created_by: Some(user.id),
            editor_ids: Json(vec![user.id]),
        })
        .await?;
        write_lines(&order, checked, Vec::new()).await?;
        Ok(order)
    })
    .await;
    let order = match &number {
        Some(number) => numbering::explain_taken_document_number(saved, number, PurchaseOrder::NOUN).await?,
        None => saved?,
    };

    inertia::flash("toast", format!("Purchase order {} created.", order.number))?;

    Ok(Redirect::to(format!("/{}/purchase-orders/{}", company.code, order.id)))
}

/// The PO page (`purchase-orders:view`). `filters` are the query of the list it was opened from
/// (none: the default list), for the previous/next arrows.
pub async fn edit(
    user: Authenticated<User>,
    company: Company,
    purchase_order: PurchaseOrder,
    Query(filters): Query<PurchaseOrderListQuery>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await?;

    let (company_id, order_id) = (company.id, purchase_order.id);
    let history = async move || audit::history(company_id, PurchaseOrder::RECORD_TYPE, order_id).await;
    let notes = async move || notes::for_record(company_id, RecordType::PurchaseOrder, order_id).await;
    let list_company = company.clone();
    let viewer: User = (*user).clone();
    let neighbours = async move || -> laravel::Result<Option<list::Neighbours>> {
        let waiting = purchase_order_list::waiting_for_me(&viewer, &list_company, &filters).await?;
        let ids: Vec<i64> = purchase_order_list::query(&list_company, &filters, waiting)
            .ordered
            .limit(MAX_ROWS as u64 + 1)
            .pluck(PurchaseOrder::id)
            .await?;
        Ok(list::neighbours(&ids, order_id, page_size(filters.per_page)))
    };

    let approval = approvals::bar(&user, &company, &purchase_order).await?;
    let can = abilities(&user, &company, Some(&purchase_order)).await?;
    // The note box's paperclip.
    let can_attach = Target::PurchaseOrder(purchase_order.clone())
        .can_attach(&user, &company)
        .await?;

    Ok(inertia::render(
        "purchase-orders/Form",
        props! {
            "approval" => Some(approval),
            "history" => inertia::defer(history).rescue(),
            "notes" => inertia::defer(notes).rescue(),
            "neighbours" => inertia::defer(neighbours).group("neighbours").rescue(),
            "order" => Some(OrderDetail::load(&company, purchase_order).await?),
            "units" => unit_choices().await?,
            "can" => can,
            "canAttach" => can_attach,
            "company" => company,
        },
    ))
}

/// Saves a PO (`purchase-orders:edit`): a draft's supplier, expected date, notes and lines; an
/// approved (or partly received) one's expected date and notes; a received one's notes. Waiting
/// for approval and cancelled ones are read-only.
pub async fn update(
    user: Authenticated<User>,
    company: Company,
    purchase_order: PurchaseOrder,
    Valid(form): Valid<PurchaseOrderForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersEdit))
        .await?;
    check_notes(&form)?;
    let order_id = purchase_order.id;

    let order = audit::transaction(async || {
        let mut order = PurchaseOrder::query()
            .filter(PurchaseOrder::id.eq(order_id) & PurchaseOrder::company_id.eq(company.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        ensure_editable(&order, &form)?;

        if order.state != PoState::Draft {
            update!(order {
                expected_date: form.expected_date,
                notes: form.notes.as_deref(),
            })
            .await?;
            return Ok(order);
        }

        let Some(supplier_id) = form.supplier_id else {
            invalid!(supplier_id => "Pick a supplier.");
        };
        // A page opened while the PO wasn't a draft sends no lines: never read that as "remove
        // every line".
        let Some(lines) = form.lines.as_deref() else {
            invalid!(state => format!("{} is a draft again. Reload to edit its lines.", order.number));
        };
        lock_supplier(&company, supplier_id, Some(order.supplier_id)).await?;
        let existing = lines_of(order.id).await?;
        let checked = check_lines(&company, supplier_id, Some(order.supplier_id), lines, &existing).await?;
        let mut editor_ids = order.editor_ids.0.clone();
        if (supplier_id != order.supplier_id || checked.changes(&existing)) && !editor_ids.contains(&user.id) {
            editor_ids.push(user.id);
        }
        update!(order {
            supplier_id: supplier_id,
            expected_date: form.expected_date,
            notes: form.notes.as_deref(),
            untaxed_total: checked.totals.untaxed_total.clone(),
            total: checked.totals.total.clone(),
            editor_ids: Json(editor_ids),
        })
        .await?;
        write_lines(&order, checked, existing).await?;
        Ok(order)
    })
    .await?;

    inertia::flash("toast", format!("Purchase order {} saved.", order.number))?;

    Ok(Redirect::back())
}

/// Refuses a save the PO's state doesn't allow, read on the locked row.
fn ensure_editable(order: &PurchaseOrder, form: &PurchaseOrderForm) -> laravel::Result<()> {
    let number = &order.number;
    match order.state {
        PoState::Draft => Ok(()),
        PoState::ToApprove => invalid!(state => format!("{number} is waiting for approval, so it can't change.")),
        PoState::Cancelled => invalid!(state => format!("{number} is cancelled, so it can't change.")),
        PoState::Approved | PoState::PartiallyReceived | PoState::Received => {
            let changes_supplier = form.supplier_id.is_some_and(|id| id != order.supplier_id);
            if changes_supplier || form.lines.is_some() {
                invalid!(state => format!(
                    "{number} is {}: its supplier and lines can't change.",
                    order.state.label().to_lowercase()
                ));
            }
            if order.state == PoState::Received && form.expected_date != order.expected_date {
                invalid!(expected_date => "Everything has been received: the expected date stays.");
            }
            Ok(())
        }
    }
}

/// Refuses notes with a NUL or a bidi override (`notes::refused_character`).
fn check_notes(form: &PurchaseOrderForm) -> laravel::Result<()> {
    if let Some(refusal) = form.notes.as_deref().and_then(notes::refused_character) {
        invalid!(notes => refusal);
    }
    Ok(())
}

/// The PO's lines in their order.
async fn lines_of(order_id: i64) -> laravel::Result<Vec<PurchaseOrderLine>> {
    PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(order_id))
        .order_by(PurchaseOrderLine::position)
        .order_by(PurchaseOrderLine::id)
        .get()
        .await
}

/// Locks the supplier `FOR SHARE` and checks it: a contact with the Supplier role, active and not
/// hidden here. The PO's current supplier (`kept`) stays even when archived or hidden since.
async fn lock_supplier(company: &Company, supplier_id: i64, kept: Option<i64>) -> laravel::Result<Partner> {
    let supplier = Partner::query()
        .filter(Partner::id.eq(supplier_id))
        .shared_lock()
        .first()
        .await?;
    let Some(supplier) = supplier else {
        invalid!(supplier_id => "Pick a supplier.");
    };
    if kept == Some(supplier.id) {
        return Ok(supplier);
    }
    if !supplier.is_supplier {
        // Not named: the user may not be allowed to see a customer.
        invalid!(supplier_id => "Pick a supplier.");
    }
    if !supplier.active {
        invalid!(supplier_id => format!("{} is archived.", supplier.name));
    }
    let hidden = Partner::query()
        .filter(Partner::id.eq(supplier.id) & Partner::hidden_in(company.id))
        .exists()
        .await?;
    if hidden {
        invalid!(supplier_id => format!("{} is hidden in {}.", supplier.name, company.name));
    }
    Ok(supplier)
}

/// A line that passed every check, ready to write.
struct CheckedLine {
    /// The existing line it updates, or none for a new one.
    id: Option<i64>,
    product: Product,
    unit: Unit,
    description: String,
    supplier_code: Option<String>,
    quantity: Decimal,
    unit_price: Decimal,
}

struct CheckedLines {
    lines: Vec<CheckedLine>,
    totals: purchasing::Totals,
}

impl CheckedLines {
    /// Whether writing these lines over `existing` adds, removes or changes one (product, unit,
    /// quantity, price or description; a move alone isn't a change): then the saver counts as
    /// "own" for approval.
    fn changes(&self, existing: &[PurchaseOrderLine]) -> bool {
        if self.lines.len() != existing.len() {
            return true;
        }
        let existing: HashMap<i64, &PurchaseOrderLine> = existing.iter().map(|line| (line.id, line)).collect();
        self.lines.iter().any(|line| {
            let Some(before) = line.id.and_then(|id| existing.get(&id)) else {
                return true;
            };
            before.product_id != line.product.id
                || before.unit_id != line.unit.id
                || before.quantity != line.quantity
                || before.unit_price != line.unit_price
                || before.description != line.description
        })
    }
}

/// Checks the lines against the PO's `existing` ones, every error at once, after locking their
/// products `FOR SHARE` in id order. A new line (or a line given another product) needs a product
/// active and not hidden here; a line keeping its product keeps it, even archived. A line keeping
/// its product with the supplier unchanged (`kept_supplier`, the PO's before this save) keeps its
/// supplier code; any other line takes the supplier's code for the product, or none. Every line's
/// unit must be of its product's category; line totals and the total must fit their columns.
async fn check_lines(
    company: &Company,
    supplier_id: i64,
    kept_supplier: Option<i64>,
    lines: &[LineForm],
    existing: &[PurchaseOrderLine],
) -> laravel::Result<CheckedLines> {
    let product_ids: BTreeSet<i64> = lines.iter().map(|line| line.product_id).collect();
    let products: HashMap<i64, Product> = Product::query()
        .filter(Product::id.is_in(product_ids.iter().copied()))
        .order_by(Product::id)
        .shared_lock()
        .get()
        .await?
        .into_iter()
        .map(|product| (product.id, product))
        .collect();
    let hidden: BTreeSet<i64> = Product::query()
        .filter(Product::id.is_in(product_ids.iter().copied()) & Product::hidden_in(company.id))
        .pluck(Product::id)
        .await?
        .into_iter()
        .collect();
    let existing: HashMap<i64, &PurchaseOrderLine> = existing.iter().map(|line| (line.id, line)).collect();
    // A unit a line starts using (a new line, or another unit or product) is locked `FOR SHARE`
    // in id order, after the products: `units::update`/`destroy` lock it `FOR UPDATE` and then
    // check it isn't in use, so it can't change category or go before this save commits. A unit
    // a line keeps is already in use, so they refuse it anyway.
    let unchanged_unit = |line: &LineForm| {
        line.id
            .and_then(|id| existing.get(&id))
            .is_some_and(|before| before.unit_id == line.unit_id && before.product_id == line.product_id)
    };
    let (kept_units, new_units): (Vec<&LineForm>, Vec<&LineForm>) = lines.iter().partition(|line| unchanged_unit(line));
    let new_unit_ids: BTreeSet<i64> = new_units.iter().map(|line| line.unit_id).collect();
    let kept_unit_ids: BTreeSet<i64> = kept_units
        .iter()
        .map(|line| line.unit_id)
        .filter(|id| !new_unit_ids.contains(id))
        .collect();
    let mut units: HashMap<i64, Unit> = HashMap::new();
    if !new_unit_ids.is_empty() {
        let locked = Unit::query()
            .filter(Unit::id.is_in(new_unit_ids))
            .order_by(Unit::id)
            .shared_lock()
            .get()
            .await?;
        units.extend(locked.into_iter().map(|unit| (unit.id, unit)));
    }
    if !kept_unit_ids.is_empty() {
        let kept = Unit::query().filter(Unit::id.is_in(kept_unit_ids)).get().await?;
        units.extend(kept.into_iter().map(|unit| (unit.id, unit)));
    }
    let prices = purchasing::supplier_prices_of(supplier_id, product_ids.iter().copied()).await?;
    let keeps_supplier = kept_supplier == Some(supplier_id);

    let mut errors = InvalidInput::new();
    let mut seen = BTreeSet::new();
    let mut checked = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let field = |name: &str| format!("lines.{index}.{name}");
        let before = match line.id {
            Some(id) => match existing.get(&id) {
                Some(before) if seen.insert(id) => Some(*before),
                Some(_) => {
                    errors.add(field("id"), "This line is listed twice.");
                    continue;
                }
                None => {
                    errors.add(field("id"), "This line isn't on this purchase order.");
                    continue;
                }
            },
            None => None,
        };
        let Some(product) = products.get(&line.product_id) else {
            errors.add(field("product_id"), "Pick a product.");
            continue;
        };
        let keeps_product = before.is_some_and(|before| before.product_id == product.id);
        if !keeps_product {
            if !product.active {
                errors.add(field("product_id"), format!("{} is archived.", product.name));
            } else if hidden.contains(&product.id) {
                errors.add(
                    field("product_id"),
                    format!("{} is hidden in {}.", product.name, company.name),
                );
            }
        }
        let unit = units
            .get(&line.unit_id)
            .filter(|unit| unit.unit_category_id == product.unit_category_id);
        let Some(unit) = unit else {
            errors.add(field("unit_id"), format!("Pick a unit of {}.", product.name));
            continue;
        };
        if line.quantity <= Decimal::default() {
            errors.add(field("quantity"), "The quantity must be above 0.");
        }
        let sent = line
            .description
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        if let Some(refusal) = sent.and_then(notes::refused_character) {
            errors.add(field("description"), refusal);
        }
        let description = match (sent, before) {
            (Some(text), _) => text.to_owned(),
            (None, Some(before)) if keeps_product => before.description.clone(),
            _ => product.name.clone(),
        };
        if !amount_fits(&purchasing::line_total(&line.quantity, &line.unit_price)) {
            errors.add(
                field("unit_price"),
                "The line total must stay below 1,000,000,000,000.00.",
            );
        }
        let supplier_code = match before {
            Some(before) if keeps_product && keeps_supplier => before.supplier_code.clone(),
            _ => prices
                .get(&product.id)
                .and_then(|prices| purchasing::pick_price(prices, &company.currency))
                .and_then(|price| price.supplier_code.clone()),
        };
        checked.push(CheckedLine {
            id: line.id,
            product: product.clone(),
            unit: unit.clone(),
            description,
            supplier_code,
            quantity: line.quantity.clone(),
            unit_price: line.unit_price.clone(),
        });
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    let totals = purchasing::totals(checked.iter().map(|line| (&line.quantity, &line.unit_price)));
    if !amount_fits(&totals.total) {
        invalid!(state => "The total must stay below 1,000,000,000,000.00.");
    }
    Ok(CheckedLines { lines: checked, totals })
}

/// Writes the checked lines in order, with their totals and their unit's factor of today, and
/// deletes the `existing` lines left out. Each through its model, so each change is in history.
/// Until taxes reach PO lines (Sprint 17, C4) every line is untaxed: `line_untaxed = line_total`.
async fn write_lines(
    order: &PurchaseOrder,
    checked: CheckedLines,
    existing: Vec<PurchaseOrderLine>,
) -> laravel::Result<()> {
    let kept: BTreeSet<i64> = checked.lines.iter().filter_map(|line| line.id).collect();
    for line in existing.iter().filter(|line| !kept.contains(&line.id)) {
        line.clone().delete().await?;
    }
    let mut existing: HashMap<i64, PurchaseOrderLine> = existing.into_iter().map(|line| (line.id, line)).collect();

    for (position, (line, line_total)) in checked.lines.into_iter().zip(checked.totals.lines).enumerate() {
        let position = i32::try_from(position).map_err(|_| laravel::Error::msg("Too many lines."))?;
        match line.id.and_then(|id| existing.remove(&id)) {
            Some(mut row) => {
                update!(row {
                    position: position,
                    product_id: line.product.id,
                    unit_category_id: line.product.unit_category_id,
                    description: &line.description,
                    supplier_code: line.supplier_code.as_deref(),
                    quantity: line.quantity.clone(),
                    unit_id: line.unit.id,
                    unit_factor: line.unit.factor.clone(),
                    unit_price: line.unit_price.clone(),
                    line_untaxed: line_total.clone(),
                    line_tax: Decimal::default().with_scale(2),
                    line_total: line_total.clone(),
                })
                .await?;
            }
            None => {
                create!(PurchaseOrderLine {
                    company_id: order.company_id,
                    purchase_order_id: order.id,
                    position: position,
                    product_id: line.product.id,
                    unit_category_id: line.product.unit_category_id,
                    description: &line.description,
                    supplier_code: line.supplier_code.as_deref(),
                    quantity: line.quantity.clone(),
                    unit_id: line.unit.id,
                    unit_factor: line.unit.factor.clone(),
                    unit_price: line.unit_price.clone(),
                    line_untaxed: line_total.clone(),
                    line_tax: Decimal::default().with_scale(2),
                    line_total: line_total.clone(),
                })
                .await?;
            }
        }
    }
    Ok(())
}

/// Purchase orders: this company's POs (`purchase-orders:view`), with search, filters, Group by
/// and numbered pages. The query, rows and headers are `purchase_order_list`, shared with the
/// export and the arrows above.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<PurchaseOrderListQuery>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersView))
        .await?;

    let waiting = purchase_order_list::waiting_for_me(&user, &company, &filters).await?;
    let list = purchase_order_list::query(&company, &filters, waiting);
    let page = list
        .ordered
        .clone()
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1);
    let rows = purchase_order_list::Rows::load(&company, list.grouping, page.items()).await?;
    let page_keys: Vec<String> = page
        .items()
        .iter()
        .filter_map(|order| list.grouping.key_of(order))
        .collect();
    let groups = purchase_order_list::group_headers(&list, page_keys, &rows).await?;

    let purchase_orders = page
        .appends(&filters)
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/purchase-orders", company.code))
        .map(|order| rows.row(order));

    let states: Vec<list::FilterOption> = PoState::ALL
        .into_iter()
        .map(|state| list::FilterOption {
            value: state.key().to_owned(),
            label: state.label().to_owned(),
        })
        .collect();
    let product_filter = list::product_filter(filters.product).await?;
    let can_create = user
        .can(CompanyPolicy::allows, (&company, &Permission::PurchaseOrdersCreate))
        .await?;

    Ok(inertia::render(
        "purchase-orders/Index",
        props! {
            "purchaseOrders" => purchase_orders,
            "groups" => groups,
            "filters" => filters,
            "states" => states,
            "suppliers" => purchase_order_list::supplier_options(&company).await?,
            "productFilter" => product_filter,
            "canCreate" => can_create,
            "company" => company,
        },
    ))
}
