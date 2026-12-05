use std::collections::HashMap;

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

/// A log row, plus the company the change was made in when it's another company: an edit to a
/// product this company owns.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditRow {
    #[serde(flatten)]
    entry: HistoryEntry,
    made_in: Option<String>,
}

#[derive(db::FromRow)]
struct Actor {
    user_id: i64,
    user_name: String,
}

/// Admin → Audit log: every entry made in the company or on a record it owns, newest first, with
/// previous and next pages.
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
        .filter(AuditLog::company_id.eq(company.id) | AuditLog::owner_company_id.eq(company.id))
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
        .with_path(format!("/{}/settings/audit", company.code));
    let made_in = other_companies(&company, entries.items()).await?;
    let entries = entries.map(|log| AuditRow {
        made_in: log.company_id.and_then(|id| made_in.get(&id).cloned()),
        entry: HistoryEntry::from(log),
    });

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

/// The names of the other companies the page's entries were made in, by id.
async fn other_companies(company: &Company, logs: &[AuditLog]) -> laravel::Result<HashMap<i64, String>> {
    let mut ids: Vec<i64> = logs
        .iter()
        .filter_map(|log| log.company_id)
        .filter(|&id| id != company.id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let companies = Company::query().filter(Company::id.is_in(ids)).get().await?;
    Ok(companies.into_iter().map(|c| (c.id, c.name)).collect())
}

/// Everyone who has an entry in this company's log, with the name of their latest entry, so
/// super admins and people who left can still be picked.
async fn actors(company: &Company) -> laravel::Result<Vec<SelectOption>> {
    let company_id = company.id;
    let mut actors = db::query!(
        "SELECT DISTINCT ON (user_id) user_id, user_name FROM audit_logs \
         WHERE (company_id = {company_id} OR owner_company_id = {company_id}) AND user_id IS NOT NULL \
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
