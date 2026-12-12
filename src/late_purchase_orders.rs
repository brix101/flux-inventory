//! Late purchase orders (Sprint 15): the hourly `late-purchase-orders` task tells each late PO's
//! creator once per expected date, from System. The scheduler runs in UTC, so each company waits
//! until [`NOTIFY_FROM_HOUR`] in its own timezone (UTC when the zone is invalid).

use laravel::db;
use laravel::model::update;
use laravel::time::civil::Date;

use crate::models::{Company, NotificationData, NotificationKind, Partner, PoState, PurchaseOrder, User};
use crate::records::{self, Target};
use crate::{audit, export, notifications, purchasing};

/// The company-local hour from which a day's late notifications go out.
pub const NOTIFY_FROM_HOUR: i8 = 7;

/// Notifies the creators of every active company's late POs not yet notified for their expected
/// date. A PO or company that fails is logged and skipped, so it never holds back the others; the
/// first failure is returned at the end, for the scheduler to report. Returns how many were notified.
pub async fn notify_late_purchase_orders() -> laravel::Result<u64> {
    let companies = Company::query()
        .filter(Company::is_active.eq(true))
        .order_by(Company::id)
        .get()
        .await?;
    let mut notified = 0;
    let mut first_error = None;
    for company in companies {
        match notify_in(&company).await {
            Ok((sent, error)) => {
                notified += sent;
                if first_error.is_none() {
                    first_error = error;
                }
            }
            Err(error) => {
                tracing::error!(company = company.id, %error, "Late PO notifications failed");
                first_error.get_or_insert(error);
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(notified),
    }
}

/// One company's run: nothing before [`NOTIFY_FROM_HOUR`] there. Returns how many were notified
/// and the first PO that failed.
async fn notify_in(company: &Company) -> laravel::Result<(u64, Option<laravel::Error>)> {
    let local = laravel::now().with_time_zone(export::timezone(company));
    if local.hour() < NOTIFY_FROM_HOUR {
        return Ok((0, None));
    }
    let today = local.date();
    let ids = PurchaseOrder::query()
        .filter(
            PurchaseOrder::company_id.eq(company.id)
                & PurchaseOrder::state.is_in(PoState::OPEN_FOR_RECEIPT.to_vec())
                & PurchaseOrder::expected_date.lt(today)
                & db::Condition::from(db::raw!("late_notified_for is distinct from expected_date")),
        )
        .order_by(PurchaseOrder::id)
        .pluck(PurchaseOrder::id)
        .await?;

    let mut notified = 0;
    let mut first_error = None;
    for id in ids {
        match notify_one(company, id, today).await {
            Ok(true) => notified += 1,
            Ok(false) => {}
            Err(error) => {
                tracing::error!(company = company.id, purchase_order = id, %error, "Late PO notification failed");
                first_error.get_or_insert(error);
            }
        }
    }
    Ok((notified, first_error))
}

/// Under the PO's lock: re-checks it is still late and not yet notified for its expected date,
/// notifies the creator if they can still view it, and records the date either way. Returns
/// whether a notification went out.
async fn notify_one(company: &Company, id: i64, today: Date) -> laravel::Result<bool> {
    audit::transaction(async || {
        let Some(mut order) = PurchaseOrder::query()
            .filter(PurchaseOrder::id.eq(id) & PurchaseOrder::company_id.eq(company.id))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(false);
        };
        let Some(expected) = order.expected_date else {
            return Ok(false);
        };
        if !purchasing::is_late(order.state, order.expected_date, today) || order.late_notified_for == Some(expected) {
            return Ok(false);
        }

        let mut notified = false;
        let target = Target::PurchaseOrder(order.clone());
        if let Some(creator) = creator_who_can_view(company, &target, order.created_by).await? {
            let supplier = Partner::find(order.supplier_id).await?;
            let data = NotificationData {
                number: Some(order.number.clone()),
                supplier: supplier.map(|supplier| supplier.name),
                expected_date: Some(expected),
                ..NotificationData::default()
            };
            notifications::send(None, creator.id, company, NotificationKind::Late, &target, data).await?;
            notified = true;
        }

        // Untracked: no History entry. It also moves `updated_at`, the approval version, which
        // only drafts and POs waiting for approval use, and those are never late.
        update!(order {
            late_notified_for: Some(expected)
        })
        .await?;
        Ok(notified)
    })
    .await
}

/// The PO's creator while still among its viewers in the company ([`records::fresh_viewers_among`]:
/// a member with `purchase-orders:view`; a super admin only while a member). The permissions are
/// read fresh because this is the re-check under the PO's lock, after any access change committed
/// since (a test also changes access between runs in one task).
async fn creator_who_can_view(
    company: &Company,
    target: &Target,
    created_by: Option<i64>,
) -> laravel::Result<Option<User>> {
    let Some(creator_id) = created_by else {
        return Ok(None);
    };
    Ok(records::fresh_viewers_among(company, target, &[creator_id])
        .await?
        .into_iter()
        .next())
}
