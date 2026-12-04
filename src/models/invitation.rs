use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::audit::{Audited, ModelEvent, Record};
use crate::models::Company;

#[model]
pub struct Invitation {
    pub id: i64,
    pub company_id: i64,
    pub email: String,
    pub invited_by_id: Option<i64>,
    pub expires_at: Timestamp,
    pub accepted_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
}

impl Invitation {
    pub fn is_open(&self) -> bool {
        self.accepted_at.is_none() && self.expires_at > laravel::now().into()
    }
}

impl Audited for Invitation {
    const TRACKED: &'static [(&'static str, &'static str)] = &[("email", "Email"), ("accepted_at", "Accepted")];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new("invitation", self.id, &self.email, Some(self.company_id)).on("company", self.company_id))
    }

    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        match event {
            ModelEvent::Created => Some("invitation.sent"),
            ModelEvent::Updated if changed.contains(&"accepted_at") && self.accepted_at.is_some() => {
                Some("invitation.accepted")
            }
            _ => None,
        }
    }
}
