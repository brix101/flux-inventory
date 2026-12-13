//! Sales → Pricelists (Sprint 17, slice B3): the list (`pricelists:view`), Create
//! (`pricelists:create`), the pricelist page with its rules under one Save (`pricelists:edit` in
//! any company), and Delete (`pricelists:delete`, only while no company uses it). Every route
//! answers 404 until then. Archive is `pricelist_archives`.

use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, Pricelist, User};

pub async fn index(_user: Authenticated<User>, _company: Company) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn create(_user: Authenticated<User>, _company: Company) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn store(_user: Authenticated<User>, _company: Company) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn edit(_user: Authenticated<User>, _company: Company, _pricelist: Pricelist) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn update(_user: Authenticated<User>, _company: Company, _pricelist: Pricelist) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}

pub async fn destroy(
    _user: Authenticated<User>,
    _company: Company,
    _pricelist: Pricelist,
) -> laravel::Result<Response> {
    Err(laravel::abort(404))
}
