use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::access::Permission;
use crate::audit::HistoryEntry;
use crate::models::{AuditLog, Company, CompanyPolicy, User};

#[laravel::query]
#[derive(Serialize)]
pub struct AuditFilters {
    user: Option<i64>,
    #[validate(max_length(64))]
    event: Option<String>,
    #[validate(max_length(64))]
    record_type: Option<String>,
    from: Option<Date>,
    to: Option<Date>,
}

#[derive(Serialize)]
struct SelectOption {
    value: String,
    label: String,
}

/// Admin → Audit log: every entry in the company, newest first.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<AuditFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::AuditView))
        .await?;

    let start_of = |date: Date| -> laravel::Result<_> { Ok(date.at(0, 0, 0, 0).in_tz(&company.timezone)?.timestamp()) };
    let from = filters.from.map(start_of).transpose()?;
    let until = filters
        .to
        .map(|d| d.tomorrow().map_err(laravel::Error::from).and_then(start_of))
        .transpose()?;

    let entries = AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id))
        .when_some(filters.user, |q, id| q.filter(AuditLog::user_id.eq(id)))
        .when_some(filters.event.clone(), |q, event| q.filter(AuditLog::event.eq(event)))
        .when_some(filters.record_type.clone(), |q, kind| {
            q.filter(AuditLog::record_type.eq(kind))
        })
        .when_some(from, |q, from| q.filter(AuditLog::created_at.ge(from)))
        .when_some(until, |q, until| q.filter(AuditLog::created_at.lt(until)))
        .order_by(AuditLog::id.desc())
        .paginate(50)
        .await?
        .with_query_string()
        .map(HistoryEntry::from);

    let users: Vec<SelectOption> = company
        .users()
        .query()
        .order_by(User::name)
        .get()
        .await?
        .into_iter()
        .map(|u| SelectOption {
            value: u.id.to_string(),
            label: u.name,
        })
        .collect();
    let events = distinct(&company, AuditLog::event).await?;
    let record_types = distinct(&company, AuditLog::record_type).await?;

    Ok(inertia::render(
        "settings/audit/Index",
        props! {
            "company" => company,
            "entries" => entries,
            "filters" => filters,
            "users" => users,
            "events" => events,
            "recordTypes" => record_types,
        },
    ))
}

async fn distinct(company: &Company, column: laravel::model::Column<AuditLog, String>) -> laravel::Result<Vec<String>> {
    let mut values = AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id))
        .distinct()
        .pluck(column)
        .await?;
    values.sort();
    Ok(values)
}
