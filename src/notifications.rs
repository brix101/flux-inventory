//! Notifications: written by [`send`] inside the change's own `audit::transaction` (a failed save
//! notifies nobody), read back only by their user and only for active companies they still belong
//! to ([`visible_to`]). A line's text is built when read ([`lines`]): when the reader may no
//! longer view the record, it drops the record's name and everything else that names it.

use std::collections::HashMap;

use laravel::db::{self, Builder, Json};
use laravel::model::create;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::{Company, Notification, NotificationData, NotificationKind, User};
use crate::records::{RecordType, Target};

/// How long a notification is kept, read or not.
pub const KEEP_DAYS: i64 = 90;

/// Who a notification without an actor (low stock, Sprint 20) says caused it.
pub const SYSTEM: &str = "System";

/// Notifies `recipient_id` in `company` about `target`, from `actor` (none: the system). Call it
/// inside the save's `audit::transaction`, so a save that fails afterwards leaves no notification.
pub async fn send(
    actor: Option<&User>,
    recipient_id: i64,
    company: &Company,
    kind: NotificationKind,
    target: &Target,
    data: NotificationData,
) -> laravel::Result<Notification> {
    create!(Notification {
        user_id: recipient_id,
        company_id: company.id,
        kind: kind,
        actor_id: actor.map(|actor| actor.id),
        actor_name: actor.map_or_else(|| SYSTEM.to_owned(), |actor| actor.name.clone()),
        record_type: target.record_type(),
        record_id: target.id(),
        data: Json(data),
        created_at: laravel::now().timestamp(),
    })
    .await
}

/// The user's own notifications in the active companies they still belong to. Leaving a company
/// (or its deactivation) hides them; joining again shows them again until the cleanup.
pub fn visible_to(user: &User) -> Builder<Notification> {
    Notification::query().filter(
        Notification::user_id.eq(user.id)
            & db::Condition::from(db::raw!(
                "exists (select 1 from company_user cu join companies c on c.id = cu.company_id \
                 where cu.company_id = notifications.company_id and cu.user_id = notifications.user_id \
                 and c.is_active)"
            )),
    )
}

/// The bell's count: unread notifications across every company the user can still open.
pub async fn unread_count(user: &User) -> laravel::Result<u64> {
    visible_to(user).filter(Notification::read_at.is_null()).count().await
}

/// Deletes notifications older than [`KEEP_DAYS`], read or not; the daily `prune-notifications`
/// task. Returns how many went.
pub async fn prune() -> laravel::Result<u64> {
    let cutoff = laravel::now().minus(KEEP_DAYS.days()).timestamp();
    Notification::query()
        .filter(Notification::created_at.lt(cutoff))
        .delete()
        .await
}

/// A company as a line names it, with the currency its amounts are formatted in.
#[derive(Clone, Serialize)]
pub struct LineCompany {
    pub id: i64,
    pub name: String,
    pub code: String,
    pub currency: String,
}

/// One notification as its reader sees it. `lib/notifications.ts` builds the sentence.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationLine {
    pub id: i64,
    pub company: LineCompany,
    pub kind: NotificationKind,
    /// "System" when nobody caused it.
    pub actor_name: String,
    pub record_type: RecordType,
    /// The record's name now; none when the reader may no longer view it (or it is gone).
    pub label: Option<String>,
    /// Empty when `label` is none.
    pub data: NotificationData,
    pub read_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

/// Builds `user`'s lines, checking each record's view permission in its own company now. Pass
/// only notifications from [`visible_to`].
pub async fn lines(user: &User, notifications: Vec<Notification>) -> laravel::Result<Vec<NotificationLine>> {
    let mut company_ids: Vec<i64> = notifications.iter().map(|n| n.company_id).collect();
    company_ids.sort_unstable();
    company_ids.dedup();
    let companies: HashMap<i64, Company> = Company::query()
        .filter(Company::id.is_in(company_ids))
        .get()
        .await?
        .into_iter()
        .map(|company| (company.id, company))
        .collect();

    let mut labels: HashMap<(i64, RecordType, i64), Option<String>> = HashMap::new();
    let mut lines = Vec::with_capacity(notifications.len());
    for notification in notifications {
        let Some(company) = companies.get(&notification.company_id) else {
            continue;
        };
        let key = (company.id, notification.record_type, notification.record_id);
        let label = match labels.get(&key) {
            Some(label) => label.clone(),
            None => {
                let label = visible_label(user, company, notification.record_type, notification.record_id).await?;
                labels.insert(key, label.clone());
                label
            }
        };
        lines.push(NotificationLine {
            id: notification.id,
            company: LineCompany {
                id: company.id,
                name: company.name.clone(),
                code: company.code.clone(),
                currency: company.currency.clone(),
            },
            kind: notification.kind,
            actor_name: notification.actor_name,
            record_type: notification.record_type,
            data: if label.is_some() {
                notification.data.0
            } else {
                NotificationData::default()
            },
            label,
            read_at: notification.read_at,
            created_at: notification.created_at,
        });
    }
    Ok(lines)
}

/// The record's name when `user` may view it in `company`.
async fn visible_label(
    user: &User,
    company: &Company,
    record_type: RecordType,
    id: i64,
) -> laravel::Result<Option<String>> {
    let Some(target) = Target::find(record_type, id).await? else {
        return Ok(None);
    };
    Ok(target.can_view(user, company).await?.then(|| target.label().to_owned()))
}
