use laravel::auth::Authenticated;
use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::access::Permission;
use crate::audit::{self, HistoryEntry};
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

#[derive(db::FromRow)]
struct Actor {
    user_id: i64,
    user_name: String,
}

/// Admin → Audit log: every entry in the company, newest first, with previous and next pages.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<AuditFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::AuditView))
        .await?;

    // A date the calendar can't hold (like the day after 9999-12-31) means no limit on that side.
    let start_of =
        |date: Date| -> Option<Timestamp> { Some(date.at(0, 0, 0, 0).in_tz(&company.timezone).ok()?.timestamp()) };
    let from = filters.from.and_then(start_of);
    let until = filters.to.and_then(|d| d.tomorrow().ok()).and_then(start_of);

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
        .cursor_paginate(50)
        .await?
        .with_query_string()
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/settings/audit", company.code))
        .map(HistoryEntry::from);

    let users = actors(&company).await?;

    Ok(inertia::render(
        "settings/audit/Index",
        props! {
            "company" => company,
            "entries" => entries,
            "filters" => filters,
            "users" => users,
            "events" => audit::EVENTS,
            "recordTypes" => audit::RECORD_TYPES,
        },
    ))
}

/// Everyone who has an entry in this company's log, with the name of their latest entry, so
/// super admins and people who left can still be picked.
async fn actors(company: &Company) -> laravel::Result<Vec<SelectOption>> {
    let company_id = company.id;
    let mut actors = db::query!(
        "SELECT DISTINCT ON (user_id) user_id, user_name FROM audit_logs \
         WHERE company_id = {company_id} AND user_id IS NOT NULL \
         ORDER BY user_id, id DESC"
    )
    .select_as::<Actor>()
    .await?;
    actors.sort_by(|a, b| a.user_name.cmp(&b.user_name));
    Ok(actors
        .into_iter()
        .map(|actor| SelectOption {
            value: actor.user_id.to_string(),
            label: actor.user_name,
        })
        .collect())
}
