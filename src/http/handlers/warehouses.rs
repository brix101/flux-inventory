use laravel::auth::Authenticated;
use laravel::inertia::Page;
use laravel::prelude::*;

use crate::models::{Company, User, Warehouse};

/// The new warehouse form (`locations:create`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn create(_user: Authenticated<User>, _company: Company) -> laravel::Result<Page> {
    Err(laravel::abort(404))
}

/// Creates a warehouse (`locations:create`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn store(_user: Authenticated<User>, _company: Company) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}

/// A warehouse's page with its History (`locations:view`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn edit(_user: Authenticated<User>, _company: Company, _warehouse: Warehouse) -> laravel::Result<Page> {
    Err(laravel::abort(404))
}

/// Renames a warehouse (`locations:edit`).
///
/// A stub until Sprint 8 Part B builds it.
pub async fn update(_user: Authenticated<User>, _company: Company, _warehouse: Warehouse) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}
