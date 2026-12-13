//! Requisitions (Sprint 17): the list (`requisitions:view`; its query is `requisition_list`) and
//! the requisition page: create a requisition, open it, and save its needed-by date, reason and
//! lines. Cancel is `requisition_cancellations`, Back to draft `requisition_drafts`. There is no
//! delete: a number never disappears.
//!
//! Every save locks the requisition row first and re-checks its state under the lock, then the
//! suppliers it starts using `FOR SHARE` in id order (Create purchase orders locks the same row
//! first, then the suppliers), then the lines' products and new units, as the PO page does.
//! `numbering::next` runs in the same transaction.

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
use laravel::validation::{InvalidInput, Sometimes, ValidatesRequest, invalid};
use serde::Serialize;

use crate::access::{self, Permission};
use crate::approvals::{self, Approvable};
use crate::audit;
use crate::export::MAX_ROWS;
use crate::list::{self, page_size};
use crate::models::{
    Company, CompanyPolicy, Partner, Product, ProductType, PurchaseOrder, PurchaseOrderLine, Requisition,
    RequisitionLine, RequisitionState, Unit, User,
};
use crate::notes;
use crate::numbering;
use crate::purchasing;
use crate::records::{RecordType, Target};
use crate::requisition_list::{self, RequisitionListQuery};

/// Purchase → Requisitions (`requisitions:view`): this company's requisitions, newest first, with
/// search, filters, Group by state and numbered pages. The POs column comes only with
/// `purchase-orders:view`.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<RequisitionListQuery>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;
    let sees_orders = access::allows(&user, &company, Permission::PurchaseOrdersView).await?;

    let waiting = requisition_list::waiting_for_me(&user, &company, &filters).await?;
    let list = requisition_list::query(&company, &filters, waiting);
    let page = list
        .ordered
        .clone()
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1);
    let rows = requisition_list::Rows::load(&company, list.grouping, page.items(), sees_orders).await?;
    let page_keys: Vec<String> = page
        .items()
        .iter()
        .filter_map(|requisition| list.grouping.key_of(requisition))
        .collect();
    let groups = requisition_list::group_headers(&list, page_keys).await?;

    let requisitions = page
        .appends(&filters)
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/requisitions", company.code))
        .map(|requisition| rows.row(requisition));

    let states: Vec<list::FilterOption> = RequisitionState::ALL
        .into_iter()
        .map(|state| list::FilterOption {
            value: state.key().to_owned(),
            label: state.label().to_owned(),
        })
        .collect();
    let product_filter = list::product_filter(filters.product).await?;
    let can_create = user
        .can(CompanyPolicy::allows, (&company, &Permission::RequisitionsCreate))
        .await?;

    Ok(inertia::render(
        "requisitions/Index",
        props! {
            "requisitions" => requisitions,
            "groups" => groups,
            "filters" => filters,
            "states" => states,
            "productFilter" => product_filter,
            "canCreate" => can_create,
            "company" => company,
        },
    ))
}

/// The requisition form. A draft's Save sends everything; an approved one's Save (`requisitions:fulfill`)
/// sends the same, and only the lines' suppliers may differ from what is saved.
#[laravel::input]
pub struct RequisitionForm {
    #[validate(date, label = "needed by date")]
    needed_by: Option<Date>,
    #[validate(max_length(500))]
    reason: Option<String>,
    #[validate(bail, max_items(200))]
    lines: Option<Vec<LineForm>>,
    /// The requisition's [`Approvable::version`] the page showed: a save from a page that showed
    /// an older one is refused. Absent: not checked.
    #[validate(max_length(64))]
    version: Option<String>,
}

/// One line as the page sends it.
#[laravel::input]
pub struct LineForm {
    /// A line of this requisition, or none for a new line.
    id: Option<i64>,
    #[validate(required, label = "product")]
    product_id: i64,
    /// In `unit_id`; above 0, at most 3 decimals and below 10^11.
    #[validate(required, decimal(0, 3), min_value(0), max_value(99999999999))]
    quantity: Decimal,
    #[validate(required, label = "unit")]
    unit_id: i64,
    /// Read only from users with `suppliers:view`; absent (or from anyone else), a saved line keeps
    /// its supplier and a new line has none.
    #[validate(label = "supplier")]
    supplier_id: Sometimes<Option<i64>>,
    #[validate(max_length(200))]
    note: Option<String>,
}

/// Every save needs `requisitions:view`; creating also `requisitions:create`, saving
/// `requisitions:edit` (a draft) or `requisitions:fulfill` (an approved one's suppliers), checked
/// again from fresh grants on the locked row. Refused before the form is read.
impl ValidatesRequest for RequisitionForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        if !user
            .can(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
            .await?
        {
            return Ok(false);
        }
        if request.method() == Method::POST {
            return user
                .can(CompanyPolicy::allows, (&company, &Permission::RequisitionsCreate))
                .await;
        }
        Ok(user
            .can(CompanyPolicy::allows, (&company, &Permission::RequisitionsEdit))
            .await?
            || user
                .can(CompanyPolicy::allows, (&company, &Permission::RequisitionsFulfill))
                .await?)
    }
}

/// A record picker's chosen record: `{value, label}`.
#[derive(Serialize)]
struct Named {
    value: i64,
    label: String,
}

/// A PO as a link (`RequisitionPoLink`).
#[derive(Serialize, Clone)]
struct PoLink {
    id: i64,
    number: String,
}

/// A requisition as its page shows it (`RequisitionPageRequisition` in `types/requisitions.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RequisitionDetail {
    id: i64,
    number: String,
    state: RequisitionState,
    /// [`Approvable::version`]: sent back with Save, so a stale page is refused.
    version: String,
    needed_by: Option<Date>,
    reason: Option<String>,
    created_by: Option<String>,
    created_at: Timestamp,
    approved_at: Option<Timestamp>,
    ordered_by: Option<String>,
    ordered_at: Option<Timestamp>,
    cancelled_by: Option<String>,
    cancelled_at: Option<Timestamp>,
    cancel_reason: Option<String>,
    /// The POs made from it, oldest first; left out (the key is absent) without
    /// `purchase-orders:view` (decided 2026-12-13).
    #[serde(skip_serializing_if = "Option::is_none")]
    purchase_orders: Option<Vec<PoLink>>,
    lines: Vec<LineDetail>,
}

/// One line as the page shows it (`RequisitionPageLine`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LineDetail {
    id: i64,
    position: i32,
    product: Named,
    quantity: Decimal,
    unit_id: i64,
    unit_category_id: i64,
    /// Left out (the key is absent) without `suppliers:view`.
    #[serde(skip_serializing_if = "Option::is_none")]
    supplier: Option<Option<Named>>,
    note: Option<String>,
    /// The PO it became; left out (the key is absent) without `purchase-orders:view`.
    #[serde(skip_serializing_if = "Option::is_none")]
    purchase_order: Option<Option<PoLink>>,
}

impl RequisitionDetail {
    async fn load(requisition: Requisition, sees_suppliers: bool, sees_orders: bool) -> laravel::Result<Self> {
        let lines = lines_of(&requisition).await?;
        let product_ids: Vec<i64> = lines.iter().map(|line| line.product_id).collect();
        let products: HashMap<i64, String> = Product::query()
            .filter(Product::id.is_in(product_ids))
            .get()
            .await?
            .into_iter()
            .map(|product| (product.id, purchasing::product_label(&product.sku, &product.name)))
            .collect();
        let suppliers: HashMap<i64, String> = if sees_suppliers {
            let ids: Vec<i64> = lines.iter().filter_map(|line| line.supplier_id).collect();
            Partner::query()
                .filter(Partner::id.is_in(ids))
                .get()
                .await?
                .into_iter()
                .map(|partner| (partner.id, partner.name))
                .collect()
        } else {
            HashMap::new()
        };
        let purchase_orders: Vec<PurchaseOrder> = PurchaseOrder::query()
            .filter(
                PurchaseOrder::requisition_id.eq(requisition.id) & PurchaseOrder::company_id.eq(requisition.company_id),
            )
            .order_by(PurchaseOrder::id)
            .get()
            .await?;
        let po_line_ids: Vec<i64> = lines.iter().filter_map(|line| line.purchase_order_line_id).collect();
        let po_of_line: HashMap<i64, i64> = PurchaseOrderLine::query()
            .filter(PurchaseOrderLine::id.is_in(po_line_ids))
            .get()
            .await?
            .into_iter()
            .map(|line| (line.id, line.purchase_order_id))
            .collect();
        let links: HashMap<i64, PoLink> = purchase_orders
            .iter()
            .map(|order| {
                (
                    order.id,
                    PoLink {
                        id: order.id,
                        number: order.number.clone(),
                    },
                )
            })
            .collect();
        let user_ids: Vec<i64> = [requisition.created_by, requisition.ordered_by, requisition.cancelled_by]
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

        Ok(RequisitionDetail {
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
                    supplier: sees_suppliers.then(|| {
                        line.supplier_id.map(|id| Named {
                            value: id,
                            label: suppliers.get(&id).cloned().unwrap_or_else(|| format!("#{id}")),
                        })
                    }),
                    purchase_order: sees_orders.then(|| {
                        line.purchase_order_line_id
                            .and_then(|id| po_of_line.get(&id))
                            .and_then(|order_id| links.get(order_id))
                            .cloned()
                    }),
                    id: line.id,
                    position: line.position,
                    quantity: line.quantity.with_scale(3),
                    unit_id: line.unit_id,
                    unit_category_id: line.unit_category_id,
                    note: line.note,
                })
                .collect(),
            purchase_orders: sees_orders.then(|| {
                purchase_orders
                    .into_iter()
                    .map(|order| PoLink {
                        id: order.id,
                        number: order.number,
                    })
                    .collect()
            }),
            created_by: name_of(requisition.created_by),
            ordered_by: name_of(requisition.ordered_by),
            cancelled_by: name_of(requisition.cancelled_by),
            version: requisition.version(),
            id: requisition.id,
            number: requisition.number,
            state: requisition.state,
            needed_by: requisition.needed_by,
            reason: requisition.reason,
            created_at: requisition.created_at,
            approved_at: requisition.approved_at,
            ordered_at: requisition.ordered_at,
            cancelled_at: requisition.cancelled_at,
            cancel_reason: requisition.cancel_reason,
        })
    }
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

/// What the page lets the user do (`RequisitionAbilities`).
#[derive(Serialize)]
struct Abilities {
    create: bool,
    edit: bool,
    cancel: bool,
    fulfill: bool,
    order: bool,
}

async fn abilities(user: &User, company: &Company) -> laravel::Result<Abilities> {
    let can = async |permission: Permission| user.can(CompanyPolicy::allows, (company, &permission)).await;
    let fulfill = can(Permission::RequisitionsFulfill).await?;
    Ok(Abilities {
        create: can(Permission::RequisitionsCreate).await?,
        edit: can(Permission::RequisitionsEdit).await?,
        cancel: can(Permission::RequisitionsCancel).await?,
        order: fulfill && can(Permission::PurchaseOrdersCreate).await?,
        fulfill,
    })
}

/// The new requisition page (`requisitions:create`). The number comes on create.
pub async fn create(user: Authenticated<User>, company: Company) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsCreate))
        .await?;

    Ok(inertia::render(
        "requisitions/Form",
        props! {
            "requisition" => None::<RequisitionDetail>,
            "approval" => None::<approvals::Bar>,
            "units" => unit_choices().await?,
            "can" => abilities(&user, &company).await?,
            "company" => company,
        },
    ))
}

/// Creates a draft requisition with the next `REQ` number; its creator is its first editor.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<RequisitionForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsCreate))
        .await?;
    let reason = checked_reason(&form)?;
    let sees_suppliers = access::allows(&user, &company, Permission::SuppliersView).await?;
    let lines = form.lines.as_deref().unwrap_or_default();

    let mut number = None;
    let saved = audit::transaction(async || {
        let checked = check_lines(&company, lines, &[], sees_suppliers).await?;
        let given = number.insert(numbering::next(&company, Requisition::NUMBER_CODE).await?);
        let requisition = create!(Requisition {
            company_id: company.id,
            number: given.as_str(),
            needed_by: form.needed_by,
            reason: reason.as_deref(),
            created_by: Some(user.id),
            editor_ids: Json(vec![user.id]),
        })
        .await?;
        write_lines(&requisition, checked, Vec::new()).await?;
        Ok(requisition)
    })
    .await;
    let requisition = match &number {
        Some(number) => numbering::explain_taken_document_number(saved, number, Requisition::NOUN).await?,
        None => saved?,
    };

    inertia::flash("toast", format!("Requisition {} created.", requisition.number))?;

    Ok(Redirect::to(format!(
        "/{}/requisitions/{}",
        company.code, requisition.id
    )))
}

/// The requisition page (`requisitions:view`). Without `suppliers:view` the lines carry no
/// supplier and History hides the lines' supplier changes. `filters` are the query of the list it
/// was opened from (none: the default list), for the previous/next arrows. `approval` is the
/// approval bar for the viewer (`approvals::bar`).
pub async fn edit(
    user: Authenticated<User>,
    company: Company,
    requisition: Requisition,
    Query(filters): Query<RequisitionListQuery>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;
    let sees_suppliers = access::allows(&user, &company, Permission::SuppliersView).await?;
    let sees_orders = access::allows(&user, &company, Permission::PurchaseOrdersView).await?;

    let (company_id, requisition_id) = (company.id, requisition.id);
    let history = async move || -> laravel::Result<Vec<audit::HistoryEntry>> {
        let entries = audit::history(company_id, Requisition::RECORD_TYPE, requisition_id).await?;
        Ok(if sees_suppliers {
            entries
        } else {
            audit::without_field(entries, RequisitionLine::RECORD_TYPE, RequisitionLine::SUPPLIER)
        })
    };
    let notes = async move || notes::for_record(company_id, RecordType::Requisition, requisition_id).await;
    let list_company = company.clone();
    let viewer: User = (*user).clone();
    let neighbours = async move || -> laravel::Result<Option<list::Neighbours>> {
        let waiting = requisition_list::waiting_for_me(&viewer, &list_company, &filters).await?;
        let ids: Vec<i64> = requisition_list::query(&list_company, &filters, waiting)
            .ordered
            .limit(MAX_ROWS as u64 + 1)
            .pluck(Requisition::id)
            .await?;
        Ok(list::neighbours(&ids, requisition_id, page_size(filters.per_page)))
    };
    let can_attach = Target::Requisition(requisition.clone())
        .can_attach(&user, &company)
        .await?;
    let approval = approvals::bar(&user, &company, &requisition).await?;

    Ok(inertia::render(
        "requisitions/Form",
        props! {
            "history" => inertia::defer(history).rescue(),
            "notes" => inertia::defer(notes).rescue(),
            "neighbours" => inertia::defer(neighbours).group("neighbours").rescue(),
            "approval" => Some(approval),
            "requisition" => Some(RequisitionDetail::load(requisition, sees_suppliers, sees_orders).await?),
            "units" => unit_choices().await?,
            "can" => abilities(&user, &company).await?,
            "canAttach" => can_attach,
            "company" => company,
        },
    ))
}

/// Saves a requisition: a draft's needed-by date, reason and lines (`requisitions:edit`); an
/// approved one's line suppliers only (`requisitions:fulfill`). Waiting, ordered and cancelled
/// requisitions are read-only. A line change makes the saver an editor ("own" for approval).
pub async fn update(
    user: Authenticated<User>,
    company: Company,
    requisition: Requisition,
    Valid(form): Valid<RequisitionForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::RequisitionsView))
        .await?;
    let reason = checked_reason(&form)?;
    let requisition_id = requisition.id;

    let requisition = audit::transaction(async || {
        let mut requisition = Requisition::query()
            .filter(Requisition::id.eq(requisition_id) & Requisition::company_id.eq(company.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let number = requisition.number.clone();
        // Access may have changed since the request started: decide from the database now.
        let grants = access::fresh_grants(company.id, user.id).await?;
        let holds = |permission: Permission| user.is_super_admin || grants.allows(permission);
        laravel::abort_unless(holds(Permission::RequisitionsView), 403)?;
        let sees_suppliers = holds(Permission::SuppliersView);
        match requisition.state {
            RequisitionState::Draft => laravel::abort_unless(holds(Permission::RequisitionsEdit), 403)?,
            RequisitionState::Approved => laravel::abort_unless(holds(Permission::RequisitionsFulfill), 403)?,
            RequisitionState::ToApprove => {
                invalid!(state => format!("{number} is waiting for approval, so it can't change."))
            }
            RequisitionState::Ordered => invalid!(state => format!("{number} is ordered, so it can't change.")),
            RequisitionState::Cancelled => invalid!(state => format!("{number} is cancelled, so it can't change.")),
        }
        if form
            .version
            .as_deref()
            .is_some_and(|seen| seen != requisition.version())
        {
            invalid!(state => format!("{number} changed since this page opened. Reload to see the changes."));
        }
        // Every page that can save sends its lines: never read their absence as "remove every line".
        let Some(lines) = form.lines.as_deref() else {
            invalid!(state => format!("Reload {number} to edit its lines."));
        };
        let existing = lines_of(&requisition).await?;
        if requisition.state == RequisitionState::Approved {
            ensure_only_suppliers_change(&requisition, form.needed_by, reason.as_deref(), lines, &existing)?;
        }
        let checked = check_lines(&company, lines, &existing, sees_suppliers).await?;
        let lines_change = changes(&checked, &existing);
        let mut editor_ids = requisition.editor_ids.0.clone();
        // Only a draft's line changes make it the saver's own; supplier picks after approval don't
        // (decided 2026-12-13).
        if lines_change && requisition.state == RequisitionState::Draft && !editor_ids.contains(&user.id) {
            editor_ids.push(user.id);
        }
        let header_change = form.needed_by != requisition.needed_by || reason != requisition.reason;
        if lines_change || header_change {
            // `updated_at` moves on every real change: a save of the lines alone is a new version too.
            update!(requisition {
                needed_by: form.needed_by,
                reason: reason.as_deref(),
                editor_ids: Json(editor_ids),
                updated_at: laravel::now().timestamp(),
            })
            .await?;
        }
        write_lines(&requisition, checked, existing).await?;
        Ok(requisition)
    })
    .await?;

    inertia::flash("toast", format!("Requisition {} saved.", requisition.number))?;

    Ok(Redirect::back())
}

/// The reason, trimmed (blank: none), refused with a NUL or a bidi override.
fn checked_reason(form: &RequisitionForm) -> laravel::Result<Option<String>> {
    let reason = form
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|reason| !reason.is_empty());
    if let Some(refusal) = reason.and_then(notes::refused_character) {
        invalid!(reason => refusal);
    }
    Ok(reason.map(str::to_owned))
}

/// A line's note as saved: trimmed, blank as none.
fn note_of(line: &LineForm) -> Option<&str> {
    line.note.as_deref().map(str::trim).filter(|note| !note.is_empty())
}

/// On an approved requisition only the lines' suppliers may change: the same lines in the same
/// order, with the same product, quantity, unit and note, and the same needed-by date and reason.
fn ensure_only_suppliers_change(
    requisition: &Requisition,
    needed_by: Option<Date>,
    reason: Option<&str>,
    lines: &[LineForm],
    existing: &[RequisitionLine],
) -> laravel::Result<()> {
    let same_header = needed_by == requisition.needed_by && reason == requisition.reason.as_deref();
    let same_lines = lines.len() == existing.len()
        && lines.iter().zip(existing).all(|(line, before)| {
            line.id == Some(before.id)
                && line.product_id == before.product_id
                && line.unit_id == before.unit_id
                && line.quantity == before.quantity
                && note_of(line) == before.note.as_deref()
        });
    if !same_header || !same_lines {
        invalid!(state => format!(
            "{} is approved: only each line's supplier can change.",
            requisition.number
        ));
    }
    Ok(())
}

/// The requisition's lines in their order.
async fn lines_of(requisition: &Requisition) -> laravel::Result<Vec<RequisitionLine>> {
    RequisitionLine::query()
        .filter(
            RequisitionLine::requisition_id.eq(requisition.id) & RequisitionLine::company_id.eq(requisition.company_id),
        )
        .order_by(RequisitionLine::position)
        .order_by(RequisitionLine::id)
        .get()
        .await
}

/// A line that passed every check, ready to write.
struct CheckedLine {
    /// The existing line it updates, or none for a new one.
    id: Option<i64>,
    product: Product,
    unit_id: i64,
    quantity: Decimal,
    supplier_id: Option<i64>,
    note: Option<String>,
}

/// Whether writing these lines over `existing` adds, removes or changes one (product, unit,
/// quantity, supplier or note; a move alone isn't a change).
fn changes(checked: &[CheckedLine], existing: &[RequisitionLine]) -> bool {
    if checked.len() != existing.len() {
        return true;
    }
    let existing: HashMap<i64, &RequisitionLine> = existing.iter().map(|line| (line.id, line)).collect();
    checked.iter().any(|line| {
        let Some(before) = line.id.and_then(|id| existing.get(&id)) else {
            return true;
        };
        before.product_id != line.product.id
            || before.unit_id != line.unit_id
            || before.quantity != line.quantity
            || before.supplier_id != line.supplier_id
            || before.note != line.note
    })
}

/// Checks the lines against the requisition's `existing` ones, every error at once. Locks, in this
/// order: the suppliers the lines start using `FOR SHARE` by id, the products by id, then the
/// units the lines start using. A new line (or one given another product) needs a product active
/// and not hidden here; a line keeping its product keeps it, even archived. A supplier a line
/// starts using must be an active supplier not hidden here; a line keeping its supplier keeps it.
/// Without `suppliers:view` (`sees_suppliers`) the sent suppliers are ignored: a saved line keeps
/// its own and a new one has none. Every unit must be of its product's category.
async fn check_lines(
    company: &Company,
    lines: &[LineForm],
    existing: &[RequisitionLine],
    sees_suppliers: bool,
) -> laravel::Result<Vec<CheckedLine>> {
    let existing: HashMap<i64, &RequisitionLine> = existing.iter().map(|line| (line.id, line)).collect();
    let before_of = |line: &LineForm| line.id.and_then(|id| existing.get(&id).copied());
    let supplier_of = |line: &LineForm| match (&line.supplier_id, before_of(line)) {
        (Sometimes::Present(supplier_id), _) if sees_suppliers => *supplier_id,
        (_, before) => before.and_then(|before| before.supplier_id),
    };

    let new_supplier_ids: BTreeSet<i64> = lines
        .iter()
        .filter_map(|line| {
            let supplier_id = supplier_of(line)?;
            let kept = before_of(line).is_some_and(|before| before.supplier_id == Some(supplier_id));
            (!kept).then_some(supplier_id)
        })
        .collect();
    let mut suppliers: HashMap<i64, Partner> = HashMap::new();
    let mut hidden_suppliers: BTreeSet<i64> = BTreeSet::new();
    if !new_supplier_ids.is_empty() {
        let locked = Partner::query()
            .filter(Partner::id.is_in(new_supplier_ids.iter().copied()))
            .order_by(Partner::id)
            .shared_lock()
            .get()
            .await?;
        suppliers.extend(locked.into_iter().map(|partner| (partner.id, partner)));
        hidden_suppliers = Partner::query()
            .filter(Partner::id.is_in(new_supplier_ids.iter().copied()) & Partner::hidden_in(company.id))
            .pluck(Partner::id)
            .await?
            .into_iter()
            .collect();
    }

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
    let hidden_products: BTreeSet<i64> = Product::query()
        .filter(Product::id.is_in(product_ids.iter().copied()) & Product::hidden_in(company.id))
        .pluck(Product::id)
        .await?
        .into_iter()
        .collect();

    // As on the PO page: a unit a line starts using is locked `FOR SHARE` in id order, so it can't
    // change category or go before this save commits; a unit a line keeps is already in use.
    let keeps_unit = |line: &LineForm| {
        before_of(line).is_some_and(|before| before.unit_id == line.unit_id && before.product_id == line.product_id)
    };
    let new_unit_ids: BTreeSet<i64> = lines
        .iter()
        .filter(|line| !keeps_unit(line))
        .map(|line| line.unit_id)
        .collect();
    let kept_unit_ids: BTreeSet<i64> = lines
        .iter()
        .filter(|line| keeps_unit(line))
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
                    errors.add(field("id"), "This line isn't on this requisition.");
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
            if product.product_type == ProductType::Service {
                // A requisition asks for stock: a service has none.
                errors.add(
                    field("product_id"),
                    format!("{} is a service: only stocked products can be requested.", product.name),
                );
            } else if !product.active {
                errors.add(field("product_id"), format!("{} is archived.", product.name));
            } else if hidden_products.contains(&product.id) {
                errors.add(
                    field("product_id"),
                    format!("{} is hidden in {}.", product.name, company.name),
                );
            }
        }
        let unit = units
            .get(&line.unit_id)
            .filter(|unit| unit.unit_category_id == product.unit_category_id);
        if unit.is_none() {
            errors.add(field("unit_id"), format!("Pick a unit of {}.", product.name));
        }
        if line.quantity <= Decimal::default() {
            errors.add(field("quantity"), "The quantity must be above 0.");
        }
        let supplier_id = supplier_of(line);
        let keeps_supplier = before.is_some_and(|before| before.supplier_id == supplier_id);
        if let Some(id) = supplier_id.filter(|_| !keeps_supplier) {
            let refusal = match suppliers.get(&id) {
                // A contact that isn't a supplier is named nowhere: the user may not see it.
                None => Some("Pick a supplier.".to_owned()),
                Some(supplier) if !supplier.is_supplier => Some("Pick a supplier.".to_owned()),
                Some(supplier) if !supplier.active => Some(format!("{} is archived.", supplier.name)),
                Some(supplier) if hidden_suppliers.contains(&id) => {
                    Some(format!("{} is hidden in {}.", supplier.name, company.name))
                }
                Some(_) => None,
            };
            if let Some(refusal) = refusal {
                errors.add(field("supplier_id"), refusal);
            }
        }
        let note = note_of(line);
        if let Some(refusal) = note.and_then(notes::refused_character) {
            errors.add(field("note"), refusal);
        }
        if let Some(unit) = unit {
            checked.push(CheckedLine {
                id: line.id,
                product: product.clone(),
                unit_id: unit.id,
                quantity: line.quantity.clone(),
                supplier_id,
                note: note.map(str::to_owned),
            });
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }
    Ok(checked)
}

/// Writes the checked lines in order and deletes the `existing` lines left out, each through its
/// model, so each change is in the requisition's History.
async fn write_lines(
    requisition: &Requisition,
    checked: Vec<CheckedLine>,
    existing: Vec<RequisitionLine>,
) -> laravel::Result<()> {
    let kept: BTreeSet<i64> = checked.iter().filter_map(|line| line.id).collect();
    for line in existing.iter().filter(|line| !kept.contains(&line.id)) {
        line.clone().delete().await?;
    }
    let mut existing: HashMap<i64, RequisitionLine> = existing.into_iter().map(|line| (line.id, line)).collect();

    for (position, line) in checked.into_iter().enumerate() {
        let position = i32::try_from(position).map_err(|_| laravel::Error::msg("Too many lines."))?;
        match line.id.and_then(|id| existing.remove(&id)) {
            Some(mut row) => {
                update!(row {
                    position: position,
                    product_id: line.product.id,
                    unit_category_id: line.product.unit_category_id,
                    quantity: line.quantity,
                    unit_id: line.unit_id,
                    supplier_id: line.supplier_id,
                    note: line.note.as_deref(),
                })
                .await?;
            }
            None => {
                create!(RequisitionLine {
                    company_id: requisition.company_id,
                    requisition_id: requisition.id,
                    position: position,
                    product_id: line.product.id,
                    unit_category_id: line.product.unit_category_id,
                    quantity: line.quantity,
                    unit_id: line.unit_id,
                    supplier_id: line.supplier_id,
                    note: line.note.as_deref(),
                })
                .await?;
            }
        }
    }
    Ok(())
}
