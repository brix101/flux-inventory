//! Odoo-style history: who created or changed what, in words people read.
//!
//! Audited models list the fields they track. Their model events, plus named changes such as a
//! user's groups, become one `audit_logs` entry per record per save. Inside
//! [`transaction`], entries are collected, merged per record and written just before commit, so
//! a failed save leaves nothing behind.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use laravel::db::{self, Json, Value};
use laravel::model::{Model, create};
use laravel::{context, time::Timestamp};
use serde::{Deserialize, Serialize};

use crate::models::{AuditLog, User};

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
}

/// A model whose creates, updates and deletes are logged. Implement it next to the model, and
/// add its three listeners in `src/listeners/audit.rs`.
pub trait Audited: Model {
    /// The columns to log, with the label people see. Columns not listed are never logged.
    const TRACKED: &'static [(&'static str, &'static str)];

    fn audit_record(&self) -> Record;

    /// How to show a tracked value (already turned into text by [`readable`]), such as a
    /// customer's name for `customer_id`. Defaults to the text itself.
    fn display(
        column: &'static str,
        raw: Option<String>,
    ) -> impl Future<Output = laravel::Result<Option<String>>> + Send {
        let _ = column;
        async move { Ok(raw) }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    record: Record,
    event: String,
    changes: Vec<FieldChange>,
}

tokio::task_local! {
    static PENDING: Arc<Mutex<Vec<Entry>>>;
}

/// Runs `f` in a database transaction and writes its audit entries, merged per record, just
/// before the commit. Use it instead of `db::transaction` for every write to audited data.
pub async fn transaction<T>(f: impl AsyncFnOnce() -> laravel::Result<T>) -> laravel::Result<T> {
    let pending = Arc::new(Mutex::new(Vec::new()));

    PENDING
        .scope(
            pending.clone(),
            db::transaction(async move |_| {
                let out = f().await?;
                let entries = std::mem::take(&mut *pending.lock().expect("audit buffer"));
                for entry in merge(entries) {
                    write(entry).await?;
                }
                Ok(out)
            }),
        )
        .await
}

/// Records a named change, such as `user.access_changed` with the field "Groups". Inside
/// [`transaction`] it joins the record's other changes of the same save.
pub async fn change(
    record: Record,
    event: &str,
    field: &str,
    old: Option<String>,
    new: Option<String>,
) -> laravel::Result<()> {
    push(Entry {
        record,
        event: event.to_owned(),
        changes: vec![FieldChange {
            field: field.to_owned(),
            old,
            new,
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
    let mut changes = Vec::new();
    for (column, label) in M::TRACKED {
        let new = M::display(column, column_value(model, column)).await?;
        if new.is_some() {
            changes.push(FieldChange {
                field: (*label).to_owned(),
                old: None,
                new,
            });
        }
    }
    push(Entry {
        record: model.audit_record(),
        event: "created".to_owned(),
        changes,
    })
    .await
}

pub async fn updated<M: Audited>(model: &M, changes: &laravel::model::Changes<M>) -> laravel::Result<()> {
    let mut fields = Vec::new();
    for change in changes.iter() {
        let Some((column, label)) = M::TRACKED.iter().find(|(c, _)| *c == change.column) else {
            continue;
        };
        let old = M::display(column, readable(&change.old)).await?;
        let new = M::display(column, readable(&change.new)).await?;
        if old != new {
            fields.push(FieldChange {
                field: (*label).to_owned(),
                old,
                new,
            });
        }
    }
    if fields.is_empty() {
        return Ok(());
    }
    push(Entry {
        record: model.audit_record(),
        event: "updated".to_owned(),
        changes: fields,
    })
    .await
}

pub async fn deleted<M: Audited>(model: &M) -> laravel::Result<()> {
    let mut changes = Vec::new();
    for (column, label) in M::TRACKED {
        let old = M::display(column, column_value(model, column)).await?;
        if old.is_some() {
            changes.push(FieldChange {
                field: (*label).to_owned(),
                old,
                new: None,
            });
        }
    }
    push(Entry {
        record: model.audit_record(),
        event: "deleted".to_owned(),
        changes,
    })
    .await
}

fn column_value<M: Model>(model: &M, column: &str) -> Option<String> {
    M::META
        .columns
        .iter()
        .find(|field| field.name == column)
        .and_then(|field| readable(&(field.value)(model)))
}

/// A stored value as text, or `None` when it's empty.
pub fn readable(value: &Value<'_>) -> Option<String> {
    match value {
        Value::Boolean(v) => v.map(|b| if b { "Yes" } else { "No" }.to_owned()),
        Value::SmallInteger(v) => v.map(|n| n.to_string()),
        Value::Integer(v) => v.map(|n| n.to_string()),
        Value::BigInteger(v) => v.map(|n| n.to_string()),
        Value::UnsignedInteger(v) => v.map(|n| n.to_string()),
        Value::Real(v) => v.map(|n| n.to_string()),
        Value::Double(v) => v.map(|n| n.to_string()),
        Value::Text(v) => v.as_ref().filter(|s| !s.is_empty()).map(|s| s.to_string()),
        Value::Date(v) => v.map(|d| d.to_string()),
        Value::Time(v) => v.map(|t| t.to_string()),
        Value::DateTime(v) => v.map(|d| d.to_string()),
        Value::Timestamp(v) => v.map(|t| t.strftime("%Y-%m-%d %H:%M UTC").to_string()),
        Value::Decimal(v) => v.as_ref().map(|d| d.to_string()),
        Value::Uuid(v) => v.map(|u| u.to_string()),
        Value::Ulid(v) => v.map(|u| u.to_string()),
        _ => None,
    }
}

async fn push(entry: Entry) -> laravel::Result<()> {
    match PENDING.try_with(Arc::clone) {
        Ok(pending) => {
            pending.lock().expect("audit buffer").push(entry);
            Ok(())
        }
        Err(_) => write(entry).await,
    }
}

fn rank(event: &str) -> u8 {
    match event {
        "created" => 3,
        "deleted" => 2,
        "updated" => 0,
        _ => 1,
    }
}

/// One entry per record: the strongest event wins, and each field keeps its first old value
/// and its last new one. Fields that end where they started, and entries left with nothing to
/// say, are dropped.
fn merge(entries: Vec<Entry>) -> Vec<Entry> {
    let mut merged: Vec<Entry> = Vec::new();
    for entry in entries {
        let same = merged.iter_mut().find(|e| {
            e.record.record_type == entry.record.record_type
                && e.record.record_id == entry.record.record_id
                && e.record.company_id == entry.record.company_id
        });
        let Some(existing) = same else {
            merged.push(entry);
            continue;
        };
        if rank(&entry.event) > rank(&existing.event) {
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
        .filter_map(|mut entry| {
            entry.changes.retain(|c| c.old != c.new);
            let keep = !entry.changes.is_empty() || matches!(entry.event.as_str(), "created" | "deleted");
            keep.then_some(entry)
        })
        .collect()
}

async fn write(entry: Entry) -> laravel::Result<()> {
    let user_id: Option<i64> = context::get_hidden("audit.user_id");
    let user_name: Option<String> = context::get_hidden("audit.user_name");
    let request_id: Option<String> = context::get_hidden("audit.request_id");
    let ip: Option<IpAddr> = context::get_hidden::<String>("audit.ip").and_then(|ip| ip.parse().ok());

    create!(AuditLog {
        company_id: entry.record.company_id,
        user_id: user_id,
        user_name: user_name.unwrap_or_else(|| "System".to_owned()),
        event: entry.event,
        record_type: entry.record.record_type,
        record_id: entry.record.record_id,
        record_label: entry.record.label,
        subject_type: entry.record.subject_type,
        subject_id: entry.record.subject_id,
        changes: Json(entry.changes),
        request_id: request_id,
        ip: ip,
        created_at: laravel::now().timestamp(),
    })
    .await?;
    Ok(())
}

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

/// A record's history in one company, newest first.
pub async fn history(company_id: i64, subject_type: &str, subject_id: i64) -> laravel::Result<Vec<HistoryEntry>> {
    let logs = AuditLog::query()
        .filter(
            AuditLog::company_id.eq(company_id)
                & AuditLog::subject_type.eq(subject_type)
                & AuditLog::subject_id.eq(subject_id),
        )
        .order_by(AuditLog::id.desc())
        .limit(200)
        .get()
        .await?;
    Ok(logs.into_iter().map(HistoryEntry::from).collect())
}
