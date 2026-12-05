use laravel::foundation::ApplicationBuilder;
use laravel::prelude::*;
use laravel::{Application, inertia, model};

use crate::http::middleware::HandleInertiaRequests;
use crate::models::User;
use crate::{listeners, routes};

laravel::db::migrations!(fn migrations = "database/migrations");

/// The notice after a form whose page expired (a CSRF failure), shown as `props.status`.
pub const PAGE_EXPIRED: &str = "This page expired. Please try again.";

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_events(|events, _| listeners::audit::register(events))
        .with_errors(|errors, _| {
            // CSRF runs before `HandleInertiaRequests`, so an expired form would get the framework's
            // own 419 page. Send Inertia visits back to the form with a notice instead; `303` makes
            // the browser follow with a GET (see the Inertia guide, "Expired pages").
            errors.respond(|response, _error, request| {
                if response.status() == 419 && request.header("X-Inertia").is_some() {
                    return Redirect::back()
                        .status(303)
                        .with("status", PAGE_EXPIRED)
                        .into_response();
                }

                response
            });
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .health("/up");
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
}

pub fn create() -> Application {
    configure().create()
}
