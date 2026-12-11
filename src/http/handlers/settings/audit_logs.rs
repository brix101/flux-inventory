use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::access::Permission;
use crate::audit::{self, HistoryEntry};
use crate::models::{
    AuditLog, Company, CompanyPartner, CompanyPolicy, CompanyProduct, MoveKind, Partner, PurchaseOrder,
    PurchaseOrderLine, StockMove, SupplierPrice, User, ViewableRoles,
};

#[laravel::query]
#[derive(Serialize)]
pub struct AuditFilters {
    user: Option<i64>,
    #[validate(max_length(64))]
    event: Option<String>,
    #[validate(max_length(64))]
    record_type: Option<String>,
    from: Option<Date>,
    to: Option<Date>,
}

#[derive(Serialize)]
struct SelectOption {
    value: String,
    label: String,
}

/// A log row, plus the company the change was made in when it's another company: an edit to a
/// product this company owns.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditRow {
    #[serde(flatten)]
    entry: HistoryEntry,
    made_in: Option<String>,
}

#[derive(db::FromRow)]
struct Actor {
    user_id: i64,
    user_name: String,
}

/// Admin → Audit log: every entry made in the company or on a record it owns, newest first, with
/// previous and next pages.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<AuditFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::AuditView))
        .await?;

    let visible = Visible::to(&user, &company).await?;
    let entries = query(&company, &filters, visible)
        .cursor_paginate(50)
        .await?
        .with_query_string()
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/settings/audit", company.code));
    let made_in = other_companies(&company, entries.items()).await?;
    let entries = entries.map(|log| AuditRow {
        made_in: log.company_id.and_then(|id| made_in.get(&id).cloned()),
        entry: HistoryEntry::from(visible_changes(log, visible.cost)),
    });

    let users = actors(&company, visible).await?;

    Ok(inertia::render(
        "settings/audit/Index",
        props! {
            "company" => company,
            "entries" => entries,
            "filters" => filters,
            "users" => users,
            "events" => visible.events(),
            "recordTypes" => visible.record_types(),
        },
    ))
}

/// What the viewer may read in the log, as on the product page: average costs only with
/// `products:edit` here, stock moves only with `stock-movements:view` (they name quantities per
/// location), a contact's entries only when the viewer may see the contact as it is now (a
/// customer with `customers:view`, a supplier with `suppliers:view`), as on the contact page,
/// purchase orders (and their lines) only with `purchase-orders:view`, and supplier prices only
/// with `suppliers:view` (decided 2026-12-10).
#[derive(Clone, Copy, Debug)]
pub struct Visible {
    pub cost: bool,
    pub moves: bool,
    pub contacts: ViewableRoles,
    pub purchase_orders: bool,
    pub supplier_prices: bool,
}

impl Visible {
    /// Everything, for a viewer with every permission.
    pub const ALL: Visible = Visible {
        cost: true,
        moves: true,
        contacts: ViewableRoles::ALL,
        purchase_orders: true,
        supplier_prices: true,
    };

    pub async fn to(user: &User, company: &Company) -> laravel::Result<Self> {
        let can = async |permission: Permission| user.can(CompanyPolicy::allows, (company, &permission)).await;
        Ok(Visible {
            cost: can(Permission::ProductsEdit).await?,
            moves: can(Permission::StockMovementsView).await?,
            contacts: ViewableRoles::load(user, company).await?,
            purchase_orders: can(Permission::PurchaseOrdersView).await?,
            supplier_prices: can(Permission::SuppliersView).await?,
        })
    }

    /// Whether the viewer may see some contacts.
    fn contacts(self) -> bool {
        self.contacts.any()
    }

    /// The event filter's options: without moves, no `stock.*` events; without contacts, no
    /// `partner.*` events; without purchase orders, no `po.*` events.
    fn events(self) -> Vec<&'static str> {
        let move_events = MoveKind::ALL.map(MoveKind::event);
        audit::EVENTS
            .iter()
            .copied()
            .filter(|event| self.moves || !move_events.contains(event))
            .filter(|event| self.contacts() || !event.starts_with("partner."))
            .filter(|event| self.purchase_orders || !event.starts_with("po."))
            .collect()
    }

    /// The record type filter's options: without moves, no "Stock move"; without contacts, no
    /// contact types; without purchase orders, no PO types; without suppliers, no supplier prices.
    fn record_types(self) -> Vec<&'static str> {
        audit::RECORD_TYPES
            .iter()
            .copied()
            .filter(|kind| self.moves || *kind != StockMove::RECORD_TYPE)
            .filter(|kind| self.contacts() || !CONTACT_RECORD_TYPES.contains(kind))
            .filter(|kind| self.purchase_orders || !PO_RECORD_TYPES.contains(kind))
            .filter(|kind| self.supplier_prices || *kind != SupplierPrice::RECORD_TYPE)
            .collect()
    }
}

/// The record types of a purchase order's own entries, for the record type filter's options.
const PO_RECORD_TYPES: [&str; 2] = [PurchaseOrder::RECORD_TYPE, PurchaseOrderLine::RECORD_TYPE];

/// The record types of a contact's own entries, for the record type filter's options.
const CONTACT_RECORD_TYPES: [&str; 2] = [Partner::RECORD_TYPE, CompanyPartner::RECORD_TYPE];

/// The entry without its average cost change when the viewer may not see it (pass each entry of
/// [`query`] through it). Entries whose only change was the cost are already left out by the query.
pub(crate) fn visible_changes(mut log: AuditLog, show_cost: bool) -> AuditLog {
    if !show_cost && log.record_type == COST_RECORD_TYPE {
        log.changes
            .0
            .retain(|change| change.field != CompanyProduct::AVERAGE_COST);
    }
    log
}

const COST_RECORD_TYPE: &str = "product_settings";

/// Every entry made in the company or on a record it owns that matches the filters, newest first:
/// the Audit log page and its export share it. As in the product page's History, without
/// `visible.cost` product settings entries that changed only the average cost are left out,
/// without `visible.moves` stock move entries, contact entries the viewer may not see
/// ([`contact_visible`]), without `visible.purchase_orders` everything shown on a purchase order
/// (its own entries and its lines'), and without `visible.supplier_prices` supplier price entries.
pub(crate) fn query(company: &Company, filters: &AuditFilters, visible: Visible) -> db::Builder<AuditLog> {
    // A date the calendar can't hold (like the day after 9999-12-31) means no limit on that side.
    let start_of =
        |date: Date| -> Option<Timestamp> { Some(date.at(0, 0, 0, 0).in_tz(&company.timezone).ok()?.timestamp()) };
    let from = filters.from.and_then(start_of);
    let until = filters.to.and_then(|d| d.tomorrow().ok()).and_then(start_of);

    AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id) | AuditLog::owner_company_id.eq(company.id))
        .when_some(filters.user, |q, id| q.filter(AuditLog::user_id.eq(id)))
        .when_some(filters.event.clone(), |q, event| q.filter(AuditLog::event.eq(event)))
        .when_some(filters.record_type.clone(), |q, kind| {
            q.filter(AuditLog::record_type.eq(kind))
        })
        .when_some(from, |q, from| q.filter(AuditLog::created_at.ge(from)))
        .when_some(until, |q, until| q.filter(AuditLog::created_at.lt(until)))
        .when(!visible.cost, |q| q.filter(not_only_a_cost_change()))
        .when(!visible.moves, |q| {
            q.filter(AuditLog::record_type.ne(StockMove::RECORD_TYPE))
        })
        .when(visible.contacts != ViewableRoles::ALL, |q| {
            q.filter(contact_visible(visible))
        })
        .when(!visible.purchase_orders, |q| {
            q.filter(AuditLog::subject_type.ne(PurchaseOrder::RECORD_TYPE))
        })
        .when(!visible.supplier_prices, |q| {
            q.filter(AuditLog::record_type.ne(SupplierPrice::RECORD_TYPE))
        })
        .order_by(AuditLog::id.desc())
}

/// Any entry but one about a contact (its own, its settings', and anything later shown on its
/// history) when the contact, as it is now, is one the viewer may not see: a customer needs
/// `visible.contacts.customers`, a supplier `visible.contacts.suppliers`. Keyed on the subject, not the record type,
/// so a new kind of entry about a contact is covered without a change here.
fn contact_visible(visible: Visible) -> db::Expr {
    let (customers, suppliers, contact) = (
        visible.contacts.customers,
        visible.contacts.suppliers,
        Partner::RECORD_TYPE,
    );
    db::Expr::from(db::raw!(
        "(audit_logs.subject_type <> {contact} or exists (select 1 from partners p \
         where p.id = audit_logs.subject_id and ((p.is_customer and {customers}) or (p.is_supplier and {suppliers}))))"
    ))
}

/// Any entry but a product settings one whose every change is the average cost.
fn not_only_a_cost_change() -> db::Expr {
    let (record_type, field) = (COST_RECORD_TYPE, CompanyProduct::AVERAGE_COST);
    db::Expr::from(db::raw!(
        "not (record_type = {record_type} and jsonb_array_length(changes) > 0 \
         and not exists (select 1 from jsonb_array_elements(changes) change where change->>'field' <> {field}))"
    ))
}

/// The list's filters in words, for the export's history entry: `User Ana Reyes; Event updated;
/// From 2027-01-01`, or `No filters`.
pub(crate) async fn describe(company: &Company, filters: &AuditFilters) -> laravel::Result<String> {
    let mut parts = Vec::new();
    if let Some(id) = filters.user {
        // The name from the company's own log, like the filter's options: never a name this
        // company has no entry for.
        let latest = AuditLog::query()
            .filter(AuditLog::company_id.eq(company.id) | AuditLog::owner_company_id.eq(company.id))
            .filter(AuditLog::user_id.eq(id))
            .order_by(AuditLog::id.desc())
            .first()
            .await?;
        parts.push(match latest {
            Some(log) => format!("User {}", log.user_name),
            None => format!("User #{id}"),
        });
    }
    if let Some(event) = &filters.event {
        parts.push(format!("Event {event}"));
    }
    if let Some(kind) = &filters.record_type {
        parts.push(format!("Record type {kind}"));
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

/// The names of the other companies these entries were made in, by id.
pub(crate) async fn other_companies(company: &Company, logs: &[AuditLog]) -> laravel::Result<HashMap<i64, String>> {
    let mut ids: Vec<i64> = logs
        .iter()
        .filter_map(|log| log.company_id)
        .filter(|&id| id != company.id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let companies = Company::query().filter(Company::id.is_in(ids)).get().await?;
    Ok(companies.into_iter().map(|c| (c.id, c.name)).collect())
}

/// Everyone who has an entry in this company's log that the viewer may see, with the name of
/// their latest entry, so super admins and people who left can still be picked.
async fn actors(company: &Company, visible: Visible) -> laravel::Result<Vec<SelectOption>> {
    let (company_id, moves, move_type) = (company.id, visible.moves, StockMove::RECORD_TYPE);
    let (orders, order_type) = (visible.purchase_orders, PurchaseOrder::RECORD_TYPE);
    let (supplier_prices, supplier_price_type) = (visible.supplier_prices, SupplierPrice::RECORD_TYPE);
    let (customers, suppliers, contact) = (
        visible.contacts.customers,
        visible.contacts.suppliers,
        Partner::RECORD_TYPE,
    );
    let mut actors = db::query!(
        "SELECT DISTINCT ON (user_id) user_id, user_name FROM audit_logs \
         WHERE (company_id = {company_id} OR owner_company_id = {company_id}) AND user_id IS NOT NULL \
         AND ({moves} OR record_type <> {move_type}) \
         AND ({orders} OR subject_type <> {order_type}) \
         AND ({supplier_prices} OR record_type <> {supplier_price_type}) \
         AND (audit_logs.subject_type <> {contact} OR EXISTS (SELECT 1 FROM partners p \
           WHERE p.id = audit_logs.subject_id AND ((p.is_customer AND {customers}) OR (p.is_supplier AND {suppliers})))) \
         ORDER BY user_id, id DESC"
    )
    .select_as::<Actor>()
    .await?;
    actors.sort_by(|a, b| a.user_name.cmp(&b.user_name));
    Ok(actors
        .into_iter()
        .map(|actor| SelectOption {
            value: actor.user_id.to_string(),
            label: actor.user_name,
        })
        .collect())
}
