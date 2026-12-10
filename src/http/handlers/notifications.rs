use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::pagination::Paginator;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::list::page_size;
use crate::models::{Company, Notification, User};
use crate::notifications;
use crate::records::{self, Target};

#[laravel::query]
#[derive(Serialize)]
pub struct NotificationFilters {
    /// One of the user's companies; any other id lists nothing.
    company: Option<i64>,
    /// `unread`; anything else lists them all.
    show: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    per_page: Option<u64>,
}

/// The `{notification}` of a route, as a plain id: a notification belongs to a user, not to the
/// company in the URL, so it is looked up through `notifications::find_visible`, never bound.
#[derive(Deserialize)]
pub struct NotificationParams {
    pub notification: i64,
}

/// A company the list can be filtered by.
#[derive(Serialize)]
struct CompanyOption {
    id: i64,
    name: String,
    code: String,
}

/// See all: the user's notifications from every company they still belong to, newest first. Each
/// line names its record only when the user may still view it there.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<NotificationFilters>,
) -> laravel::Result<Page> {
    // Only `unread` goes back to the page and into the page links.
    let mut filters = filters;
    filters.show = filters.show.filter(|show| show == "unread");
    let unread_only = filters.show.is_some();
    let page = notifications::visible_to(&user)
        .when_some(filters.company, |q, id| q.filter(Notification::company_id.eq(id)))
        .when(unread_only, |q| q.filter(Notification::read_at.is_null()))
        .order_by(Notification::id.desc())
        .paginate(page_size(filters.per_page))
        .await?;
    let (total, per_page, current_page) = (page.total(), page.per_page(), page.current_page());
    let lines = notifications::lines(&user, page.into_items()).await?;
    let lines = Paginator::new(lines, total, per_page, current_page)
        .on_each_side(1)
        .appends(&filters)
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/notifications", company.code));

    let companies: Vec<CompanyOption> = user
        .companies()
        .query()
        .filter(Company::is_active.eq(true))
        .order_by(Company::name)
        .get()
        .await?
        .into_iter()
        .map(|company| CompanyOption {
            id: company.id,
            name: company.name,
            code: company.code,
        })
        .collect();

    Ok(inertia::render(
        "notifications/Index",
        props! {
            "notifications" => lines,
            "filters" => filters,
            "companies" => companies,
            "company" => company,
        },
    ))
}

/// Opening a line: marks it read and goes to its record in the notification's own company, whose
/// page checks permission again. When the user may no longer view the record (or it is gone), it
/// goes to See all instead, so the redirect never names the record. Only a visit from this site
/// marks it read ([`opened_from_this_site`]); a prefetch never does, as the user may not open it.
pub async fn show(
    user: Authenticated<User>,
    company: Company,
    Params(params): Params<NotificationParams>,
    request: Request,
) -> laravel::Result<Redirect> {
    let mut notification = notifications::find_visible(&user, params.notification).await?;
    let own_company = Company::find(notification.company_id)
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    let site = request.header("sec-fetch-site");
    if opened_from_this_site(site, request.header("referer"), request.header("host")) && !request.prefetch() {
        notifications::mark_read(&mut notification).await?;
    }

    let viewable = match Target::find(notification.record_type, notification.record_id).await? {
        Some(target) => target.can_view(&user, &own_company).await?,
        None => false,
    };
    if !viewable {
        return Ok(Redirect::to(format!("/{}/notifications", company.code)));
    }
    Ok(Redirect::to(records::url(
        &own_company,
        notification.record_type,
        notification.record_id,
    )))
}

/// Whether a GET came from the app's own pages: `Sec-Fetch-Site` says `same-origin`, or `none`
/// (typed or bookmarked); a browser that doesn't send it counts only with a `Referer` on this
/// host. Anything else (another site, a sibling subdomain) may be a link planted to clear
/// someone's notifications.
pub fn opened_from_this_site(sec_fetch_site: Option<&str>, referer: Option<&str>, host: Option<&str>) -> bool {
    match sec_fetch_site {
        Some(site) => site == "same-origin" || site == "none",
        None => match (referer.and_then(authority), host) {
            (Some(from), Some(host)) => from.eq_ignore_ascii_case(host),
            _ => false,
        },
    }
}

/// The `host[:port]` of an absolute URL, such as `localhost:8000` in `http://localhost:8000/alpha`.
fn authority(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    // Credentials in a URL (`user@host`) never name our host.
    (!authority.is_empty() && !authority.contains('@')).then_some(authority)
}
