use laravel::auth::Authenticated;
use laravel::inertia::Page;

use crate::models::{Company, User};

/// Stock: a row per product and location (`stock-levels:view`).
///
/// A stub until Sprint 8 Part C builds it.
pub async fn index(_user: Authenticated<User>, _company: Company) -> laravel::Result<Page> {
    Err(laravel::abort(404))
}
