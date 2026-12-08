//! The contact search behind the record pickers and ⌘K (JSON). A stub until the list slice.

use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, User};

pub async fn index(_user: Authenticated<User>, _company: Company) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}
