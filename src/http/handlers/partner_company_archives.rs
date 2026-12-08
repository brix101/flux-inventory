//! Hide here (`store`) and Show here (`destroy`): a contact in this company only. Stubs until the
//! settings slice.

use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, Partner, User};

pub async fn store(_user: Authenticated<User>, _company: Company, _partner: Partner) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}

pub async fn destroy(_user: Authenticated<User>, _company: Company, _partner: Partner) -> laravel::Result<Redirect> {
    Err(laravel::abort(404))
}
