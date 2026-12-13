//! Approve at once or Request approval (`POST`), Approve or Refuse (`PUT`), and Withdraw
//! (`DELETE`) on a requisition, through `approvals` (slice A3). Answers 404 until then.

use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, Requisition, User};

pub async fn store(
    _user: Authenticated<User>,
    _company: Company,
    _requisition: Requisition,
) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn update(
    _user: Authenticated<User>,
    _company: Company,
    _requisition: Requisition,
) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn destroy(
    _user: Authenticated<User>,
    _company: Company,
    _requisition: Requisition,
) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}
