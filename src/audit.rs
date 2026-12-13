//! Odoo-style history: who created or changed what, in words people read.
//!
//! Audited models list the fields they track and register their listeners with [`listen`].
//! Their model events, plus named changes such as a user's groups, become one `audit_logs` entry
//! per record per save. Inside [`transaction`], entries are collected, merged per record and
//! written just before commit, so a failed save leaves nothing behind. Writes outside it (or
//! after its commit) are written right away.
//!
//! Helpers that write audited data wrap their writes in [`transaction`], never in a plain
//! `db::transaction`: a nested [`transaction`] keeps its own entries and drops them if it fails,
//! while a plain savepoint that fails leaves its entries in the caller's save.

use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use laravel::context;
use laravel::db::{self, Json, Value};
use laravel::event::{Dispatcher, Event};
use laravel::model::{Changes, Created, Deleted, Model, Updated, create};
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::models::{AuditLog, Company, User};

/// One field of an entry, with values as people read them. `None` means empty.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldChange {
    pub field: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

/// What an entry is about: the record that changed, and the record whose history shows it.
#[derive(Clone, Debug)]
pub struct Record {
    pub record_type: &'static str,
    pub record_id: i64,
    pub label: String,
    pub company_id: Option<i64>,
    /// The owning company of a shared record (a product): its Audit log lists the entry too.
    pub owner_company_id: Option<i64>,
    pub subject_type: &'static str,
    pub subject_id: i64,
}

impl Record {
    /// A record that shows in its own history.
    pub fn new(record_type: &'static str, record_id: i64, label: impl Into<String>, company_id: Option<i64>) -> Self {
        Record {
            record_type,
            record_id,
            label: label.into(),
            company_id,
            owner_company_id: None,
            subject_type: record_type,
            subject_id: record_id,
        }
    }

    /// Lists the entry in the owning company's Audit log too, as one entry: a product edited from
    /// Alpha but owned by Beta shows in both logs.
    pub fn owned_by(mut self, owner_company_id: i64) -> Self {
        self.owner_company_id = Some(owner_company_id);
        self
    }

    /// Shows the record in another record's history, as a quotation line shows on its quotation.
    pub fn on(mut self, subject_type: &'static str, subject_id: i64) -> Self {
        self.subject_type = subject_type;
        self.subject_id = subject_id;
        self
    }

    fn same_record(&self, other: &Record) -> bool {
        self.record_type == other.record_type
            && self.record_id == other.record_id
            && self.company_id == other.company_id
    }
}

/// The model write an entry comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelEvent {
    Created,
    Updated,
    Deleted,
}

/// A model whose creates, updates and deletes are logged. Implement it next to the model, and
/// register it with one line in `src/listeners/audit.rs`.
pub trait Audited: Model {
    /// The columns to log, with the label people see. Columns not listed are never logged.
    const TRACKED: &'static [(&'static str, &'static str)];

    /// The record an entry is about. It may look up names, such as a line's product.
    fn audit_record(&self) -> impl Future<Output = laravel::Result<Record>> + Send;

    /// Whether a column's value is listed in the entry for a new record. Defaults to every tracked
    /// value that isn't empty; a settings row created on its first change leaves out its defaults.
    fn logged_on_create(column: &'static str, value: &Value<'static>) -> bool {
        let _ = (column, value);
        true
    }

    /// Whether creating a record reads as a change to it: `updated`, left out like one when it
    /// has nothing to list. For a settings row made by its first change.
    const CREATED_AS_CHANGE: bool = false;

    /// Untracked columns logged as part of a tracked one, `(tracked, with)`, such as a price and
    /// its currency: a change to either logs the tracked column, its value joined by
    /// [`Audited::shown_with`].
    const SHOWN_WITH: &'static [(&'static str, &'static str)] = &[];

    /// A tracked column's value joined with its [`Audited::SHOWN_WITH`] column's value, as one
    /// value ("PHP 12.50"). It's what entries compare and show.
    fn shown_with(column: &'static str, value: Value<'static>, with: &Value<'static>) -> Value<'static> {
        let _ = (column, with);
        value
    }

    /// A named event for this write, such as `invitation.sent`, instead of `created`, `updated`
    /// or `deleted`. `changed` lists the tracked columns the update changes, or those a create
    /// lists.
    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        let _ = (event, changed);
        None
    }

    /// How to show a tracked value, such as a customer's name for `customer_id`. Defaults to
    /// [`Format::readable`]. Only called for values that aren't empty.
    fn display(
        column: &'static str,
        value: &Value<'static>,
        format: &Format,
    ) -> impl Future<Output = laravel::Result<Option<String>>> + Send {
        let _ = column;
        async move { Ok(format.readable(value)) }
    }

    /// How an empty tracked value reads when it means something, such as "Due at once" for
    /// payment terms; `None` (the default) shows it as empty. A record's first save still leaves
    /// out empty values.
    fn display_empty(column: &'static str) -> Option<&'static str> {
        let _ = column;
        None
    }
}

/// Registers the model's create, update and delete listeners. They run inside the transaction
/// (`at_dispatch`), so the entry is collected together with the change itself.
pub fn listen<M: Audited>(events: &mut Dispatcher) {
    events
        .listen_at_dispatch(on_created::<M>)
        .listen_at_dispatch(on_updated::<M>)
        .listen_at_dispatch(on_deleted::<M>);
}

async fn on_created<M: Audited>(event: Event<Created<M>>) -> laravel::Result<()> {
    created(&event.model).await
}

async fn on_updated<M: Audited>(event: Event<Updated<M>>) -> laravel::Result<()> {
    updated(&event.model, &event.changes).await
}

async fn on_deleted<M: Audited>(event: Event<Deleted<M>>) -> laravel::Result<()> {
    deleted(&event.model).await
}

/// How values are shown: the company's timezone for timestamps.
pub struct Format {
    timezone: TimeZone,
}

impl Format {
    pub fn new(timezone: TimeZone) -> Self {
        Format { timezone }
    }

    /// A stored value as text, or `None` when it's empty.
    pub fn readable(&self, value: &Value<'_>) -> Option<String> {
        match value {
            Value::Boolean(v) => v.map(|b| if b { "Yes" } else { "No" }.to_owned()),
            Value::SmallInteger(v) => v.map(|n| n.to_string()),
            Value::Integer(v) => v.map(|n| n.to_string()),
            Value::BigInteger(v) => v.map(|n| n.to_string()),
            Value::UnsignedInteger(v) => v.map(|n| n.to_string()),
            Value::Real(v) => v.map(|n| n.to_string()),
            Value::Double(v) => v.map(|n| n.to_string()),
            Value::Text(v) => v.as_ref().filter(|s| !s.is_empty()).map(|s| s.to_string()),
            Value::Binary(v) => v.as_ref().map(|bytes| format!("{} bytes", bytes.len())),
            Value::Date(v) => v.map(|d| d.strftime("%Y-%m-%d").to_string()),
            Value::Time(v) => v.map(|t| t.strftime("%H:%M").to_string()),
            Value::DateTime(v) => v.map(|d| d.strftime("%Y-%m-%d %H:%M").to_string()),
            Value::Timestamp(v) => v.map(|t| {
                t.to_zoned_datetime(self.timezone.clone())
                    .strftime("%Y-%m-%d %H:%M %Z")
                    .to_string()
            }),
            Value::Decimal(v) => v.as_ref().map(|d| d.to_string()),
            Value::Json(v) => v.as_ref().and_then(|json| match serde_json::to_value(json) {
                Ok(serde_json::Value::Null) => None,
                Ok(serde_json::Value::String(text)) => Some(text).filter(|s| !s.is_empty()),
                Ok(other) => Some(other.to_string()),
                Err(_) => None,
            }),
            Value::Uuid(v) => v.map(|u| u.to_string()),
            Value::Ulid(v) => v.map(|u| u.to_string()),
            Value::Vector(v) => v.as_ref().map(|values| format!("{} values", values.len())),
            other => Some(format!("{other:?}")),
        }
    }
}

/// Whether two stored values differ, as people read them: `10.4` and `10.4000` don't.
pub fn differs(old: &Value<'_>, new: &Value<'_>) -> bool {
    match (old, new) {
        (Value::Decimal(Some(old)), Value::Decimal(Some(new))) => old.normalized() != new.normalized(),
        _ => old != new,
    }
}

type Show = for<'a> fn(
    &'static str,
    &'a Value<'static>,
    &'a Format,
) -> Pin<Box<dyn Future<Output = laravel::Result<Option<String>>> + Send + 'a>>;

fn show_model<'a, M: Audited>(
    column: &'static str,
    value: &'a Value<'static>,
    format: &'a Format,
) -> Pin<Box<dyn Future<Output = laravel::Result<Option<String>>> + Send + 'a>> {
    Box::pin(async move {
        match format.readable(value) {
            Some(_) => M::display(column, value, format).await,
            None => Ok(M::display_empty(column).map(str::to_owned)),
        }
    })
}

fn show_text<'a>(
    _column: &'static str,
    value: &'a Value<'static>,
    format: &'a Format,
) -> Pin<Box<dyn Future<Output = laravel::Result<Option<String>>> + Send + 'a>> {
    Box::pin(async move { Ok(format.readable(value)) })
}

/// A field change before it's shown: raw values, so merging compares values, not text.
#[derive(Clone)]
struct Pending {
    field: String,
    column: &'static str,
    old: Option<Value<'static>>,
    new: Option<Value<'static>>,
    show: Show,
}

impl Pending {
    fn changed(&self) -> bool {
        match (&self.old, &self.new) {
            (Some(old), Some(new)) => differs(old, new),
            (None, None) => false,
            _ => true,
        }
    }
}

/// How an entry merges with others of the same record in one save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Created,
    Deleted,
    Named,
    Updated,
}

impl Kind {
    fn rank(self) -> u8 {
        match self {
            Kind::Created => 3,
            Kind::Deleted => 2,
            Kind::Named => 1,
            Kind::Updated => 0,
        }
    }
}

#[derive(Clone)]
struct Entry {
    record: Record,
    kind: Kind,
    event: String,
    changes: Vec<Pending>,
}

tokio::task_local! {
    static PENDING: Arc<Mutex<Vec<Entry>>>;
}

/// Runs `f` in a database transaction and writes its audit entries, merged per record, just
/// before the commit. Use it instead of `db::transaction` for every write to audited data.
///
/// Inside another `transaction` it runs in a savepoint: its entries join the outer save when it
/// succeeds and are dropped when it fails. Work after the commit (after-commit callbacks and
/// listeners) writes its entries right away.
pub async fn transaction<T>(f: impl AsyncFnOnce() -> laravel::Result<T>) -> laravel::Result<T> {
    let pending = Arc::new(Mutex::new(Vec::new()));

    if let Ok(outer) = PENDING.try_with(Arc::clone) {
        let inner = pending.clone();
        let out = db::transaction(async move |_| PENDING.scope(inner, f()).await).await?;
        let entries = std::mem::take(&mut *pending.lock().expect("audit buffer"));
        outer.lock().expect("audit buffer").extend(entries);
        return Ok(out);
    }

    db::transaction(async move |_| {
        let out = PENDING.scope(pending.clone(), f()).await?;
        let entries = std::mem::take(&mut *pending.lock().expect("audit buffer"));
        flush(entries).await?;
        Ok(out)
    })
    .await
}

/// Records a named change, such as `user.access_changed` with the field "Groups". Inside
/// [`transaction`] it joins the record's other changes of the same save. Nothing is recorded
/// when `old` and `new` are the same.
pub async fn change(
    record: Record,
    event: &str,
    field: &str,
    old: Option<String>,
    new: Option<String>,
) -> laravel::Result<()> {
    if old == new {
        return Ok(());
    }
    let text = |value: Option<String>| value.map(|text| Value::Text(Some(text.into())));
    push(Entry {
        record,
        kind: Kind::Named,
        event: event.to_owned(),
        changes: vec![Pending {
            field: field.to_owned(),
            column: "",
            old: text(old),
            new: text(new),
            show: show_text,
        }],
    })
    .await
}

/// Who the entries of this request are written as. The `record_audit_actor` middleware calls it
/// for signed-in requests; handlers outside it (accepting an invitation) call it themselves.
pub fn act_as(user: &User) {
    context::add_hidden("audit.user_id", user.id);
    context::add_hidden("audit.user_name", user.name.clone());
}

/// Undoes [`act_as`]: the entries written after it say "System" again.
pub fn act_as_system() {
    context::forget_hidden("audit.user_id");
    context::forget_hidden("audit.user_name");
}

/// The signed-in user the entries of this request are written as; none for System work.
pub fn actor_id() -> Option<i64> {
    context::get_hidden("audit.user_id")
}

pub fn set_request(request_id: String, ip: IpAddr) {
    context::add_hidden("audit.request_id", request_id);
    context::add_hidden("audit.ip", ip.to_string());
}

pub async fn created<M: Audited>(model: &M) -> laravel::Result<()> {
    let utc = Format::new(TimeZone::UTC);
    let changes: Vec<Pending> = M::TRACKED
        .iter()
        .filter_map(|(column, label)| {
            let value = stored_value(model, column)?;
            (utc.readable(&value).is_some() && M::logged_on_create(column, &value)).then(|| Pending {
                field: (*label).to_owned(),
                column,
                old: None,
                new: Some(value),
                show: show_model::<M>,
            })
        })
        .collect();
    let columns: Vec<&'static str> = changes.iter().map(|change| change.column).collect();
    let (kind, event) = match model.audit_event(ModelEvent::Created, &columns) {
        Some(name) => (Kind::Created, name),
        None if M::CREATED_AS_CHANGE => (Kind::Updated, "updated"),
        None => (Kind::Created, "created"),
    };
    push(Entry {
        record: model.audit_record().await?,
        kind,
        event: event.to_owned(),
        changes,
    })
    .await
}

/// The company of the current request, set by `ensure_company_member`. Shared records (products,
/// categories, units) are logged in the company they were edited from; outside a request, none.
pub fn current_company_id() -> Option<i64> {
    context::get_hidden("company_id")
}

pub async fn updated<M: Audited>(model: &M, changes: &Changes<M>) -> laravel::Result<()> {
    let change_of = |column: &str| {
        changes
            .iter()
            .find(|change| change.column == column && differs(&change.old, &change.new))
    };
    let mut fields: Vec<Pending> = Vec::new();
    for change in changes.iter() {
        // A change to a column shown with a tracked one logs the tracked column, once.
        let column = M::SHOWN_WITH
            .iter()
            .find(|(_, with)| *with == change.column)
            .map_or(change.column, |(tracked, _)| *tracked);
        let Some((column, label)) = M::TRACKED.iter().find(|(c, _)| *c == column) else {
            continue;
        };
        if fields.iter().any(|field| field.column == *column) {
            continue;
        }
        let with = M::SHOWN_WITH
            .iter()
            .find(|(tracked, _)| tracked == column)
            .map(|(_, with)| *with);
        if change_of(column).is_none() && with.and_then(change_of).is_none() {
            continue;
        }
        let value = |column: &str, old: bool| {
            change_of(column).map_or_else(
                || column_value(model, column),
                |change| Some(if old { change.old.clone() } else { change.new.clone() }),
            )
        };
        let joined = |old: bool| {
            let own = value(column, old)?;
            Some(match with.and_then(|with| value(with, old)) {
                Some(other) => M::shown_with(column, own, &other),
                None => own,
            })
        };
        let (Some(old), Some(new)) = (joined(true), joined(false)) else {
            continue;
        };
        if differs(&old, &new) {
            fields.push(Pending {
                field: (*label).to_owned(),
                column,
                old: Some(old),
                new: Some(new),
                show: show_model::<M>,
            });
        }
    }
    if fields.is_empty() {
        return Ok(());
    }
    let columns: Vec<&'static str> = fields.iter().map(|f| f.column).collect();
    let (kind, event) = match model.audit_event(ModelEvent::Updated, &columns) {
        Some(name) => (Kind::Named, name),
        None => (Kind::Updated, "updated"),
    };
    push(Entry {
        record: model.audit_record().await?,
        kind,
        event: event.to_owned(),
        changes: fields,
    })
    .await
}

pub async fn deleted<M: Audited>(model: &M) -> laravel::Result<()> {
    let utc = Format::new(TimeZone::UTC);
    let changes = M::TRACKED
        .iter()
        .filter_map(|(column, label)| {
            let value = stored_value(model, column)?;
            utc.readable(&value).is_some().then(|| Pending {
                field: (*label).to_owned(),
                column,
                old: Some(value),
                new: None,
                show: show_model::<M>,
            })
        })
        .collect();
    let event = model.audit_event(ModelEvent::Deleted, &[]).unwrap_or("deleted");
    push(Entry {
        record: model.audit_record().await?,
        kind: Kind::Deleted,
        event: event.to_owned(),
        changes,
    })
    .await
}

/// A tracked column's value as it's logged: joined with its [`Audited::SHOWN_WITH`] column.
fn stored_value<M: Audited>(model: &M, column: &'static str) -> Option<Value<'static>> {
    let value = column_value(model, column)?;
    let with = M::SHOWN_WITH
        .iter()
        .find(|(tracked, _)| *tracked == column)
        .and_then(|(_, with)| column_value(model, with));
    Some(match with {
        Some(other) => M::shown_with(column, value, &other),
        None => value,
    })
}

fn column_value<M: Model>(model: &M, column: &str) -> Option<Value<'static>> {
    M::META
        .columns
        .iter()
        .find(|field| field.name == column)
        .map(|field| (field.value)(model).into_owned())
}

async fn push(entry: Entry) -> laravel::Result<()> {
    match PENDING.try_with(Arc::clone) {
        Ok(pending) => {
            pending.lock().expect("audit buffer").push(entry);
            Ok(())
        }
        Err(_) => flush(vec![entry]).await,
    }
}

/// Merges the entries, shows their values in their company's timezone and writes them.
async fn flush(entries: Vec<Entry>) -> laravel::Result<()> {
    let mut formats: Vec<(Option<i64>, Format)> = Vec::new();
    for entry in merge(entries) {
        let company_id = entry.record.company_id;
        if !formats.iter().any(|(id, _)| *id == company_id) {
            formats.push((company_id, format_for(company_id).await?));
        }
        let (_, format) = formats.iter().find(|(id, _)| *id == company_id).expect("format");

        let mut changes = Vec::new();
        for pending in &entry.changes {
            let old = shown(pending, pending.old.as_ref(), format).await?;
            let new = shown(pending, pending.new.as_ref(), format).await?;
            if old != new {
                changes.push(FieldChange {
                    field: pending.field.clone(),
                    old,
                    new,
                });
            }
        }
        if changes.is_empty() && matches!(entry.kind, Kind::Named | Kind::Updated) {
            continue;
        }
        write(entry.record, entry.event, changes).await?;
    }
    Ok(())
}

async fn shown(pending: &Pending, value: Option<&Value<'static>>, format: &Format) -> laravel::Result<Option<String>> {
    match value {
        // Each `show` handles empty values itself (`Audited::display_empty`).
        Some(value) => (pending.show)(pending.column, value, format).await,
        None => Ok(None),
    }
}

async fn format_for(company_id: Option<i64>) -> laravel::Result<Format> {
    let Some(id) = company_id else {
        return Ok(Format::new(TimeZone::UTC));
    };
    let company = Company::query().filter(Company::id.eq(id)).first().await?;
    let timezone = company
        .and_then(|company| TimeZone::get(&company.timezone).ok())
        .unwrap_or(TimeZone::UTC);
    Ok(Format::new(timezone))
}

/// One entry per record and save: the strongest event wins, and each field keeps its first old
/// value and its last new one. Two different named events on a record stay two entries. A record
/// created and deleted in the same save leaves nothing. Fields that end where they started, and
/// entries left with nothing to say, are dropped.
fn merge(entries: Vec<Entry>) -> Vec<Entry> {
    let mut merged: Vec<Entry> = Vec::new();
    let mut vanished: Vec<Record> = Vec::new();
    for entry in entries {
        let same = merged.iter_mut().find(|e| {
            e.record.same_record(&entry.record)
                && !(e.kind == Kind::Named && entry.kind == Kind::Named && e.event != entry.event)
        });
        let Some(existing) = same else {
            merged.push(entry);
            continue;
        };
        if existing.kind == Kind::Created && entry.kind == Kind::Deleted {
            vanished.push(entry.record.clone());
        }
        if entry.kind.rank() > existing.kind.rank() {
            existing.kind = entry.kind;
            existing.event = entry.event;
        }
        existing.record.label = entry.record.label;
        existing.record.owner_company_id = entry.record.owner_company_id;
        for change in entry.changes {
            match existing.changes.iter_mut().find(|c| c.field == change.field) {
                Some(field) => field.new = change.new,
                None => existing.changes.push(change),
            }
        }
    }

    merged
        .into_iter()
        .filter(|entry| !vanished.iter().any(|record| record.same_record(&entry.record)))
        .filter_map(|mut entry| {
            entry.changes.retain(Pending::changed);
            let keep = !entry.changes.is_empty() || matches!(entry.kind, Kind::Created | Kind::Deleted);
            keep.then_some(entry)
        })
        .collect()
}

async fn write(record: Record, event: String, changes: Vec<FieldChange>) -> laravel::Result<()> {
    let user_id: Option<i64> = context::get_hidden("audit.user_id");
    let user_name: Option<String> = context::get_hidden("audit.user_name");
    let request_id: Option<String> = context::get_hidden("audit.request_id");
    let ip: Option<IpAddr> = context::get_hidden::<String>("audit.ip").and_then(|ip| ip.parse().ok());

    create!(AuditLog {
        company_id: record.company_id,
        owner_company_id: record.owner_company_id,
        user_id: user_id,
        user_name: user_name.unwrap_or_else(|| "System".to_owned()),
        event: event,
        record_type: record.record_type,
        record_id: record.record_id,
        record_label: record.label,
        subject_type: record.subject_type,
        subject_id: record.subject_id,
        changes: Json(changes),
        request_id: request_id,
        ip: ip,
        created_at: laravel::now().timestamp(),
    })
    .await?;
    Ok(())
}

/// The events the audit log can be filtered by. `lib/history.ts` has their labels.
pub const EVENTS: &[&str] = &[
    "created",
    "updated",
    "deleted",
    "attachment.deleted",
    "attachment.removed",
    "data.exported",
    "group.changed",
    "invitation.accepted",
    "invitation.sent",
    "location.archived",
    "location.restored",
    "partner.archived",
    "partner.hidden",
    "partner.restored",
    "partner.shown",
    "pricelist.archived",
    "pricelist.restored",
    "po.approval_requested",
    "po.approval_withdrawn",
    "po.approved",
    "po.cancelled",
    "po.closed",
    "po.received",
    "po.refused",
    "po.reset_to_draft",
    "product.archived",
    "product.hidden",
    "product.image_changed",
    "product.image_failed",
    "product.image_removed",
    "product.restored",
    "product.shown",
    "requisition.approval_requested",
    "requisition.approval_withdrawn",
    "requisition.approved",
    "requisition.cancelled",
    "requisition.ordered",
    "requisition.refused",
    "requisition.reset_to_draft",
    "stock.adjusted",
    "stock.received",
    "stock.transferred",
    "user.access_changed",
    "user.joined",
    "warehouse.archived",
    "warehouse.restored",
];

/// The record types the audit log can be filtered by. `lib/history.ts` has their labels.
pub const RECORD_TYPES: &[&str] = &[
    "attachment",
    "category",
    "company",
    "group",
    "invitation",
    "location",
    "partner",
    "partner_settings",
    "pricelist",
    "pricelist_item",
    "product",
    "product_settings",
    "purchase_order",
    "purchase_order_line",
    "requisition",
    "requisition_line",
    "stock_move",
    "supplier_price",
    "tax",
    "unit",
    "user",
    "warehouse",
];

/// The label people read for an event, as the History panel and the Audit log page show it
/// (`eventLabels` in `lib/history.ts`); the key itself when it has none.
pub fn event_label(event: &str) -> &str {
    match event {
        "created" => "Created",
        "updated" => "Changed",
        "deleted" => "Deleted",
        "attachment.deleted" => "Attachment deleted for good",
        "attachment.removed" => "Attachment removed",
        "data.exported" => "List exported",
        "group.changed" => "Group changed",
        "invitation.accepted" => "Invitation accepted",
        "invitation.sent" => "Invitation sent",
        "location.archived" => "Location archived",
        "location.restored" => "Location restored",
        "partner.archived" => "Contact archived",
        "partner.hidden" => "Contact hidden in this company",
        "partner.restored" => "Contact restored",
        "partner.shown" => "Contact shown in this company",
        "pricelist.archived" => "Pricelist archived",
        "pricelist.restored" => "Pricelist restored",
        "po.approval_requested" => "Approval requested",
        "po.approval_withdrawn" => "Approval request withdrawn",
        "po.approved" => "Approved",
        "po.cancelled" => "Cancelled",
        "po.closed" => "Closed",
        "po.received" => "Received",
        "po.refused" => "Refused",
        "po.reset_to_draft" => "Back to draft",
        "product.archived" => "Product archived",
        "product.hidden" => "Hidden in this company",
        "product.image_changed" => "Image changed",
        "product.image_failed" => "Image not processed",
        "product.image_removed" => "Image removed",
        "product.restored" => "Product restored",
        "product.shown" => "Shown in this company",
        "requisition.approval_requested" => "Approval requested",
        "requisition.approval_withdrawn" => "Approval request withdrawn",
        "requisition.approved" => "Approved",
        "requisition.cancelled" => "Cancelled",
        "requisition.ordered" => "Ordered",
        "requisition.refused" => "Refused",
        "requisition.reset_to_draft" => "Back to draft",
        "stock.adjusted" => "Stock adjusted",
        "stock.received" => "Stock received",
        "stock.transferred" => "Stock transferred",
        "user.access_changed" => "Access rights changed",
        "user.joined" => "Added to the company",
        "warehouse.archived" => "Warehouse archived",
        "warehouse.restored" => "Warehouse restored",
        other => other,
    }
}

/// The label people read for a record type (`recordLabels` in `lib/history.ts`); the key itself
/// when it has none.
pub fn record_type_label(record_type: &str) -> &str {
    match record_type {
        "attachment" => "Attachment",
        "category" => "Category",
        "company" => "Company",
        "group" => "Group",
        "invitation" => "Invitation",
        "location" => "Location",
        "partner" => "Contact",
        "partner_settings" => "Contact settings",
        "pricelist" => "Pricelist",
        "pricelist_item" => "Pricelist rule",
        "product" => "Product",
        "product_settings" => "Product settings",
        "purchase_order" => "Purchase order",
        "purchase_order_line" => "Purchase order line",
        "requisition" => "Requisition",
        "requisition_line" => "Requisition line",
        "stock_move" => "Stock move",
        "supplier_price" => "Supplier price",
        "tax" => "Tax",
        "unit" => "Unit",
        "user" => "User",
        "warehouse" => "Warehouse",
        other => other,
    }
}

/// Records every company shares. Their entries are logged in the company the edit was made from,
/// but show in the record's history in every company.
pub const SHARED_RECORD_TYPES: &[&str] = &[
    "product",
    "category",
    "unit",
    "partner",
    "supplier_price",
    "pricelist",
    "pricelist_item",
];

/// How many entries a record's history shows.
pub const HISTORY_LIMIT: u64 = 200;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    id: i64,
    event: String,
    user_name: String,
    record_type: String,
    record_label: String,
    changes: Vec<FieldChange>,
    created_at: Timestamp,
}

impl From<AuditLog> for HistoryEntry {
    fn from(log: AuditLog) -> Self {
        HistoryEntry {
            id: log.id,
            event: log.event,
            user_name: log.user_name,
            record_type: log.record_type,
            record_label: log.record_label,
            changes: log.changes.0,
            created_at: log.created_at,
        }
    }
}

/// Leaves a field out of a record type's entries, for a viewer who may not see it (a product's
/// average cost), and drops the entries it leaves with nothing to show.
pub fn without_field(entries: Vec<HistoryEntry>, record_type: &str, field: &str) -> Vec<HistoryEntry> {
    entries
        .into_iter()
        .filter_map(|mut entry| {
            if entry.record_type != record_type {
                return Some(entry);
            }
            let listed = entry.changes.len();
            entry.changes.retain(|change| change.field != field);
            (entry.changes.len() == listed || !entry.changes.is_empty()).then_some(entry)
        })
        .collect()
}

/// A record's history as one company sees it, newest first, at most [`HISTORY_LIMIT`] entries:
/// the company's own entries, plus edits to shared records made from any company.
pub async fn history(company_id: i64, subject_type: &str, subject_id: i64) -> laravel::Result<Vec<HistoryEntry>> {
    history_except(company_id, subject_type, subject_id, &[]).await
}

/// Like [`history`], without the entries of the `hidden` record types, for a viewer who may not
/// see them (stock moves without `stock-movements:view`). Left out in the query, so they don't
/// use up the limit.
pub async fn history_except(
    company_id: i64,
    subject_type: &str,
    subject_id: i64,
    hidden: &[&str],
) -> laravel::Result<Vec<HistoryEntry>> {
    history_without(company_id, subject_type, subject_id, hidden, &[]).await
}

/// Like [`history_except`], also without the entries of the `skipped_events` (a company's
/// settings page leaves out its `data.exported` entries). Left out in the query too.
pub async fn history_without(
    company_id: i64,
    subject_type: &str,
    subject_id: i64,
    hidden: &[&str],
    skipped_events: &[&str],
) -> laravel::Result<Vec<HistoryEntry>> {
    let logs = AuditLog::query()
        .filter(
            AuditLog::subject_type.eq(subject_type)
                & AuditLog::subject_id.eq(subject_id)
                & (AuditLog::company_id.eq(company_id) | AuditLog::record_type.is_in(SHARED_RECORD_TYPES.to_vec())),
        )
        .when(!hidden.is_empty(), |q| {
            q.filter(AuditLog::record_type.is_not_in(hidden.to_vec()))
        })
        .when(!skipped_events.is_empty(), |q| {
            q.filter(AuditLog::event.is_not_in(skipped_events.to_vec()))
        })
        .order_by(AuditLog::id.desc())
        .limit(HISTORY_LIMIT)
        .get()
        .await?;
    Ok(logs.into_iter().map(HistoryEntry::from).collect())
}
