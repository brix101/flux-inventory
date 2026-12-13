//! Settings → Taxes (Sprint 17, slice C2): the company's taxes, seen with `settings:view` and
//! changed with `settings:edit`. Every action answers 404 until that slice lands.

use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, Tax, User};

pub async fn index(_user: Authenticated<User>, _company: Company) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn create(_user: Authenticated<User>, _company: Company) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn store(_user: Authenticated<User>, _company: Company) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn edit(_user: Authenticated<User>, _company: Company, _tax: Tax) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn update(_user: Authenticated<User>, _company: Company, _tax: Tax) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}
