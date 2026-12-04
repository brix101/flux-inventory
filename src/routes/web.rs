use laravel::http::middleware::PreventRequestForgery;
use laravel::prelude::*;

use crate::http::handlers::{spike, welcome};

pub fn routes(route: &mut Router) {
    route.get("/", welcome::show);
    route
        .get("/spike/{spike_company}/items/{spike_item}", spike::show)
        .scope_bindings();

    route
        .fallback(async || laravel::abort(404))
        .without_middleware::<PreventRequestForgery>();
}
