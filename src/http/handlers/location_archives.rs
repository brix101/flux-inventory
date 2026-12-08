use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, Location, User};

/// Archives a location with no stock or reservations, never the main one (`locations:edit`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn store(_user: Authenticated<User>, _company: Company, _location: Location) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}

/// Restores an archived location (`locations:edit`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn destroy(_user: Authenticated<User>, _company: Company, _location: Location) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}
