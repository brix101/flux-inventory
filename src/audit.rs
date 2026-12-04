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
            subject_type: record_type,
            subject_id: record_id,
        }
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

    /// A named event for this write, such as `invitation.sent`, instead of `created`, `updated`
    /// or `deleted`. `changed` lists the tracked columns the update changes.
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
    Box::pin(M::display(column, value, format))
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

pub fn set_request(request_id: String, ip: IpAddr) {
    context::add_hidden("audit.request_id", request_id);
    context::add_hidden("audit.ip", ip.to_string());
}

pub async fn created<M: Audited>(model: &M) -> laravel::Result<()> {
    let utc = Format::new(TimeZone::UTC);
    let changes = M::TRACKED
        .iter()
        .filter_map(|(column, label)| {
            let value = column_value(model, column)?;
            utc.readable(&value).is_some().then(|| Pending {
                field: (*label).to_owned(),
                column,
                old: None,
                new: Some(value),
                show: show_model::<M>,
            })
        })
        .collect();
    let event = model.audit_event(ModelEvent::Created, &[]).unwrap_or("created");
    push(Entry {
        record: model.audit_record().await?,
        kind: Kind::Created,
        event: event.to_owned(),
        changes,
    })
    .await
}

pub async fn updated<M: Audited>(model: &M, changes: &Changes<M>) -> laravel::Result<()> {
    let fields: Vec<Pending> = changes
        .iter()
        .filter(|change| differs(&change.old, &change.new))
        .filter_map(|change| {
            let (column, label) = M::TRACKED.iter().find(|(c, _)| *c == change.column)?;
            Some(Pending {
                field: (*label).to_owned(),
                column,
                old: Some(change.old.clone()),
                new: Some(change.new.clone()),
                show: show_model::<M>,
            })
        })
        .collect();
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
            let value = column_value(model, column)?;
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
        Some(value) if format.readable(value).is_some() => (pending.show)(pending.column, value, format).await,
        _ => Ok(None),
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
    "group.changed",
    "invitation.accepted",
    "invitation.sent",
    "user.access_changed",
    "user.joined",
];

/// The record types the audit log can be filtered by. `lib/history.ts` has their labels.
pub const RECORD_TYPES: &[&str] = &["company", "group", "invitation", "user"];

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

/// A record's history in one company, newest first, at most [`HISTORY_LIMIT`] entries.
pub async fn history(company_id: i64, subject_type: &str, subject_id: i64) -> laravel::Result<Vec<HistoryEntry>> {
    let logs = AuditLog::query()
        .filter(
            AuditLog::company_id.eq(company_id)
                & AuditLog::subject_type.eq(subject_type)
                & AuditLog::subject_id.eq(subject_id),
        )
        .order_by(AuditLog::id.desc())
        .limit(HISTORY_LIMIT)
        .get()
        .await?;
    Ok(logs.into_iter().map(HistoryEntry::from).collect())
}
