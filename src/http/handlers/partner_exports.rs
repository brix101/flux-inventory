//! The Contacts list as `.xlsx`. A stub until the list slice.

use laravel::auth::Authenticated;
use laravel::http::Download;

use crate::models::{Company, User};

pub async fn index(_user: Authenticated<User>, _company: Company) -> laravel::Result<Download> {
    Err(laravel::abort(404))
}
