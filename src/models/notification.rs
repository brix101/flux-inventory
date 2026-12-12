use laravel::db::Json;
use laravel::model::model;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::records::RecordType;

/// Something one user should look at in one company: a mention, a request to check a record.
/// 0.2.0's notifications have no database channel, so this is the app's own table. Not audited:
/// Mark all read and the 90-day cleanup write in bulk. Write them through `notifications::send`.
#[model]
pub struct Notification {
    pub id: i64,
    pub user_id: i64,
    pub company_id: i64,
    pub kind: NotificationKind,
    /// Who caused it; their name is kept in case the account goes. None (and "System") for the
    /// system's own, such as low stock.
    pub actor_id: Option<i64>,
    pub actor_name: String,
    pub record_type: RecordType,
    pub record_id: i64,
    pub data: Json<NotificationData>,
    pub read_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    /// Named in a note.
    Mentioned,
    /// Asked to check a record (Ask to check).
    CheckRequested,
    /// Asked to approve a document: "Ana asked you to approve PO2600012 (₱75,000.00)".
    ApprovalRequested,
    /// The approval one asked for was decided: "Ben approved PO2600012", "Ben refused
    /// PO2600012: Price too high".
    ApprovalDecided,
    /// An approved or partially received PO is past its expected date (Sprint 15), sent by the
    /// system to its creator: "PO2600004 from Acme Supply is late (expected 10 Dec)".
    Late,
}

/// What a line shows beside the record's name, whichever the kind uses. Text that reveals the
/// record is dropped when the reader may no longer view it (`notifications::lines`); costs and
/// margins never go in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationData {
    /// The start of the note that mentions the reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    /// A check request's message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// A document number (Sprint 14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    /// An amount as a string, in the company's currency (Sprint 14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<String>,
    /// Why, such as a rejection's reason (Sprint 14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// An `approval_decided` notification's decision, "approved" or "refused" (Sprint 14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    /// A late PO's supplier name (Sprint 15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier: Option<String>,
    /// A late PO's expected date (Sprint 15), "2026-12-10".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_date: Option<Date>,
}
