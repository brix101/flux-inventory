use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, User};

/// Receives one product into a location (`stock-movements:create`).
///
/// A stub until Sprint 8 Part C builds it.
pub async fn store(_user: Authenticated<User>, _company: Company) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}
