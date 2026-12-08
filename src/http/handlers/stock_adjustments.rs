use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, User};

/// Adds or removes stock of one product at a location, with a reason (`stock-movements:adjust`).
///
/// A stub until Sprint 8 Part C builds it.
pub async fn store(_user: Authenticated<User>, _company: Company) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}
