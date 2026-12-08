use laravel::auth::Authenticated;
use laravel::inertia::Page;
use laravel::prelude::*;

use crate::models::{Company, Location, User};

/// Warehouses and their locations, grouped by warehouse (`locations:view`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn index(_user: Authenticated<User>, _company: Company) -> laravel::Result<Page> {
    Err(laravel::abort(404))
}

/// The new location form (`locations:create`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn create(_user: Authenticated<User>, _company: Company) -> laravel::Result<Page> {
    Err(laravel::abort(404))
}

/// Creates a location (`locations:create`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn store(_user: Authenticated<User>, _company: Company) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}

/// A location's page with its History (`locations:view`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn edit(_user: Authenticated<User>, _company: Company, _location: Location) -> laravel::Result<Page> {
    Err(laravel::abort(404))
}

/// Renames a location (`locations:edit`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn update(_user: Authenticated<User>, _company: Company, _location: Location) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}

/// Deletes a location never used (`locations:delete`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn destroy(_user: Authenticated<User>, _company: Company, _location: Location) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}
