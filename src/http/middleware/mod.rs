mod handle_inertia_requests;

use laravel::auth::Authenticated;
use laravel::http::{Next, middleware};
use laravel::prelude::*;

pub use handle_inertia_requests::HandleInertiaRequests;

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
