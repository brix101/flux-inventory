use std::net::IpAddr;

use laravel::db::Json;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::audit::FieldChange;

/// One entry of the append-only history. A database trigger refuses updates and deletes.
#[model]
pub struct AuditLog {
    pub id: i64,
    /// The company the change was made from (for shared records), or the record's own.
    pub company_id: Option<i64>,
    /// For a shared record with an owner (a product), the owning company: its Audit log lists the
    /// entry too.
    pub owner_company_id: Option<i64>,
    pub user_id: Option<i64>,
    pub user_name: String,
    pub event: String,
    pub record_type: String,
    pub record_id: i64,
    pub record_label: String,
    pub subject_type: String,
    pub subject_id: i64,
    pub changes: Json<Vec<FieldChange>>,
    pub request_id: Option<String>,
    pub ip: Option<IpAddr>,
    pub created_at: Timestamp,
}
