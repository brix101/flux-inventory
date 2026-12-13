//! Notifications: written by [`send`] inside the change's own `audit::transaction` (a failed save
//! notifies nobody), read back only by their user and only for active companies they still belong
//! to ([`visible_to`]). A line's text is built when read ([`lines`]): when the reader may no
//! longer view the record, it drops the record's name and everything else that names it.

use std::collections::HashMap;

use laravel::db::{self, Builder, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::{
    Company, Notification, NotificationData, NotificationKind, Partner, Product, PurchaseOrder, Requisition, User,
};
use crate::records::{RecordType, Target};

/// How long a notification is kept, read or not.
pub const KEEP_DAYS: i64 = 90;

/// Who a notification without an actor (low stock, Sprint 23) says caused it.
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

/// One of the user's [`visible_to`] notifications by id, or a 404: another user's, one in a
/// company they left or that was deactivated, or none at all. Never bind a `Notification` from
/// the route instead.
pub async fn find_visible(user: &User, id: i64) -> laravel::Result<Notification> {
    visible_to(user)
        .filter(Notification::id.eq(id))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))
}

/// Marks it read, keeping the time it was first read.
pub async fn mark_read(notification: &mut Notification) -> laravel::Result<()> {
    if notification.read_at.is_none() {
        update!(notification {
            read_at: Some(laravel::now().timestamp())
        })
        .await?;
    }
    Ok(())
}

/// Marks every unread [`visible_to`] notification read, in every company (Mark all read). Those
/// hidden by a left or deactivated company stay as they are. Returns how many changed.
pub async fn mark_all_read(user: &User) -> laravel::Result<u64> {
    update!(visible_to(user).filter(Notification::read_at.is_null()) {
        read_at: Some(laravel::now().timestamp())
    })
    .await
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
    /// An `approval_decided` line's decision, "approved" or "refused", kept when the rest is
    /// redacted: it says nothing about the record. From `data.decision`; rows written before it
    /// was stored are read by their reason (a refusal always has one).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<&'static str>,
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

    let targets = targets_of(&notifications).await?;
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
                let label = match targets.get(&(notification.record_type, notification.record_id)) {
                    Some(target) => target.can_view(user, company).await?.then(|| target.label().to_owned()),
                    None => None,
                };
                labels.insert(key, label.clone());
                label
            }
        };
        let decision = decision_of(&notification);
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
            decision,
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

/// See [`NotificationLine::decision`].
fn decision_of(notification: &Notification) -> Option<&'static str> {
    (notification.kind == NotificationKind::ApprovalDecided).then(|| {
        let data = &notification.data.0;
        match data.decision.as_deref() {
            Some("approved") => return "approved",
            Some("refused") => return "refused",
            _ => {}
        }
        if data.reason.is_some() { "refused" } else { "approved" }
    })
}

/// The records the notifications point at, by type and id, loaded with one query per type.
/// Records that are gone are missing from the map.
async fn targets_of(notifications: &[Notification]) -> laravel::Result<HashMap<(RecordType, i64), Target>> {
    let ids_of = |record_type: RecordType| -> Vec<i64> {
        let mut ids: Vec<i64> = notifications
            .iter()
            .filter(|n| n.record_type == record_type)
            .map(|n| n.record_id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    };
    let mut targets = HashMap::new();
    let product_ids = ids_of(RecordType::Product);
    if !product_ids.is_empty() {
        for product in Product::query().filter(Product::id.is_in(product_ids)).get().await? {
            targets.insert((RecordType::Product, product.id), Target::Product(product));
        }
    }
    let partner_ids = ids_of(RecordType::Partner);
    if !partner_ids.is_empty() {
        for partner in Partner::query().filter(Partner::id.is_in(partner_ids)).get().await? {
            targets.insert((RecordType::Partner, partner.id), Target::Partner(partner));
        }
    }
    let order_ids = ids_of(RecordType::PurchaseOrder);
    if !order_ids.is_empty() {
        for order in PurchaseOrder::query()
            .filter(PurchaseOrder::id.is_in(order_ids))
            .get()
            .await?
        {
            targets.insert((RecordType::PurchaseOrder, order.id), Target::PurchaseOrder(order));
        }
    }
    let requisition_ids = ids_of(RecordType::Requisition);
    if !requisition_ids.is_empty() {
        for requisition in Requisition::query()
            .filter(Requisition::id.is_in(requisition_ids))
            .get()
            .await?
        {
            targets.insert(
                (RecordType::Requisition, requisition.id),
                Target::Requisition(requisition),
            );
        }
    }
    Ok(targets)
}
