use laravel::auth::Authenticated;
use laravel::http::Download;

use crate::models::{Company, User};

/// The Moves list as `.xlsx` (`stock-movements:view` and `data:export`).
///
/// A stub until Sprint 8 Part C builds it.
pub async fn index(_user: Authenticated<User>, _company: Company) -> laravel::Result<Download> {
    Err(laravel::abort(404))
}
