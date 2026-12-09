use laravel::db::Json;
use laravel::model::model;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::records::RecordType;

/// A note posted on a record in one company (Odoo's "Log note"), even on a shared product or
/// contact: another company never sees it. A database trigger refuses updates and deletes, and
/// notes are not audited. Write them through `notes::post` and `notes::request_check`.
#[model]
pub struct Note {
    pub id: i64,
    pub company_id: i64,
    pub record_type: RecordType,
    pub record_id: i64,
    pub kind: NoteKind,
    /// A note's text, or a check request's message (may be empty). Plain text.
    pub body: String,
    /// Who the note mentions, or the one person asked to check, with their names when posted.
    pub mentions: Json<Vec<Mention>>,
    /// The author; their name is kept in case the account goes.
    pub user_id: Option<i64>,
    pub user_name: String,
    pub created_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    Note,
    /// Ask to check: "Ana asked Ben to check: …".
    CheckRequest,
}

/// A person a note names, as they were called when it was posted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mention {
    pub id: i64,
    pub name: String,
}
