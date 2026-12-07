mod handle_inertia_requests;

use laravel::auth::Authenticated;
use laravel::http::{Method, Next, RequestId, middleware};
use laravel::prelude::*;

pub use handle_inertia_requests::HandleInertiaRequests;

use crate::audit;
use crate::http::handlers::sessions;
use crate::models::{Company, CompanyPolicy, User};

#[middleware]
pub async fn ensure_company_member(
    user: Authenticated<User>,
    company: Company,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    user.authorize(CompanyPolicy::view, &company).await?;
    laravel::abort_unless(company.is_active, 404)?;

    laravel::context::add_hidden("company_id", company.id);

    Ok(next.run(request).await)
}

/// Writes the signed-in user, request id and IP into the request context, so audit entries
/// say who made each change.
#[middleware]
pub async fn record_audit_actor(
    user: Authenticated<User>,
    request_id: RequestId,
    request: Request,
    next: Next,
) -> Response {
    audit::act_as(&user);
    audit::set_request(request_id.to_string(), request.ip());

    next.run(request).await
}

/// Sends a guest's Inertia visit to the login page without remembering it as the page to return
/// to after logging in, which `Authenticate` would do. Those visits come from a page left open
/// after logging out (the Back button reloading a cleared history entry, a partial reload, a
/// prefetch, the dev server's reload), so the next person to log in at that browser would land
/// on the previous user's page. A page the guest opens in full is still remembered.
///
/// Any other guest GET that isn't a page (a product image left on screen after logging out, a
/// `fetch`) gets a 401 for the same reason: it is never a page to return to.
#[middleware]
pub async fn redirect_inertia_guests(request: Request, next: Next) -> laravel::Result<Response> {
    if *request.method() != Method::GET {
        return Ok(next.run(request).await);
    }
    let inertia_visit = request.header("x-inertia").is_some();
    if (inertia_visit || !is_page_request(&request)) && !request.authenticated().await? {
        if inertia_visit {
            return Ok(redirect!(sessions::create).into_response());
        }
        return Err(laravel::abort(401));
    }

    Ok(next.run(request).await)
}

/// Whether a GET is the browser opening a page. Browsers that send `Sec-Fetch-Dest` say so with
/// `document`; the others (older Safari, embedded views) ask for pages with an `Accept` that names
/// `text/html`, and for images with an image-first one. A request without either header (a test,
/// a plain client) counts as a page.
fn is_page_request(request: &Request) -> bool {
    match (request.header("sec-fetch-dest"), request.header("accept")) {
        (Some(destination), _) => destination == "document",
        (None, Some(accept)) => accept.contains("text/html"),
        (None, None) => true,
    }
}
