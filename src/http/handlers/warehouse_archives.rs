use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, User, Warehouse};

/// Archives a warehouse once all its locations are (`locations:edit`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn store(_user: Authenticated<User>, _company: Company, _warehouse: Warehouse) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}

/// Restores an archived warehouse (`locations:edit`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn destroy(
    _user: Authenticated<User>,
    _company: Company,
    _warehouse: Warehouse,
) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}
