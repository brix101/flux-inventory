//! The requisitions list as Excel (`requisitions:view` and `data:export`, slice A4). Answers 404
//! until then.

use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, User};

pub async fn index(_user: Authenticated<User>, _company: Company) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}
