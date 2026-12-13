//! Archive and restore a pricelist in every company (`pricelists:edit`, slice B3). Answers 404
//! until then.

use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, Pricelist, User};

pub async fn store(_user: Authenticated<User>, _company: Company, _pricelist: Pricelist) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn destroy(
    _user: Authenticated<User>,
    _company: Company,
    _pricelist: Pricelist,
) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}
