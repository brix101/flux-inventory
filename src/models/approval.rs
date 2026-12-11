use laravel::db::Json;
use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::records::RecordType;

/// A request to approve a document in one company: POs (Sprint 14), later requisitions and
/// quotations. At most one is open per document (a partial unique index); the document points at
/// its current one (`approval_id`, a composite key). Not audited: `approvals::*` writes the
/// document's history entries (`po.approval_requested`, ...) under the document's row lock.
#[model]
pub struct Approval {
    pub id: i64,
    pub company_id: i64,
    /// The document's type (`purchase_order`); no foreign key, one table serves every kind.
    pub record_type: RecordType,
    pub record_id: i64,
    /// Why it needs approving, with the text people read.
    pub reasons: Json<Vec<ApprovalReason>>,
    /// The document's total when asked, in the company's currency (2 decimals).
    pub amount: Decimal,
    pub requested_by: Option<i64>,
    pub requested_at: Timestamp,
    pub request_note: Option<String>,
    /// The approver the requester picked; any eligible approver may still decide.
    pub approver_id: Option<i64>,
    #[default]
    pub state: ApprovalState,
    pub decided_by: Option<i64>,
    /// Set once it's no longer open (decided or withdrawn).
    pub decided_at: Option<Timestamp>,
    /// Required when refused: the reason shown on the draft until it's requested again.
    pub decision_note: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Open,
    Approved,
    Refused,
    /// Taken back by the requester (or someone with the document's edit permission), or by a
    /// cancel.
    Withdrawn,
}

impl ApprovalState {
    pub const ALL: [ApprovalState; 4] = [
        ApprovalState::Open,
        ApprovalState::Approved,
        ApprovalState::Refused,
        ApprovalState::Withdrawn,
    ];

    /// The stored and serialized value ("open").
    pub fn key(self) -> &'static str {
        match self {
            ApprovalState::Open => "open",
            ApprovalState::Approved => "approved",
            ApprovalState::Refused => "refused",
            ApprovalState::Withdrawn => "withdrawn",
        }
    }
}

/// One reason a document needs approving: a code for the code, the text for people. Stored with
/// the requester's words ("Over your limit of 50,000.00", "Your own purchase order") and the limit
/// figure; `approvals::reason_text` words it for anyone else, with the figure only for those who
/// may see it. Sent to pages without `limit`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalReason {
    pub code: String,
    pub text: String,
    /// The limit an `over_limit` reason is about, as text ("50,000.00").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approval_state_key_is_its_serialized_value() {
        for state in ApprovalState::ALL {
            assert_eq!(serde_json::to_value(state).unwrap(), state.key());
        }
    }
}
