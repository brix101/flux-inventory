//! A company's own settings for a contact: payment terms and notes. A stub until its slice.

use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, Partner, User};

pub async fn update(_user: Authenticated<User>, _company: Company, _partner: Partner) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}
