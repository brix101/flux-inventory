mod handle_inertia_requests;

use laravel::auth::Authenticated;
use laravel::http::{Next, RequestId, middleware};
use laravel::prelude::*;

pub use handle_inertia_requests::HandleInertiaRequests;

use crate::audit;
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
