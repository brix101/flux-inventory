//! Create purchase orders (`requisitions:fulfill` and `purchase-orders:create`) from an approved
//! requisition, through `requisitions::order` (slice A5). Answers 404 until then.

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
