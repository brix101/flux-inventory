use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::http::middleware::{PreventRequestForgery, ValidateSignature};
use laravel::prelude::*;

use crate::http::handlers::{dashboard, home, invitation_logins, invitations, passwords, sessions, settings};
use crate::http::middleware::{ensure_company_member, record_audit_actor, redirect_inertia_guests};

pub fn routes(route: &mut Router) {
    route.middleware(RedirectIfAuthenticated).group(|route| {
        route.get("/login", sessions::create);
        route.post("/login", sessions::store);
        route.get("/forgot-password", passwords::create);
        route.post("/forgot-password", passwords::store);
        route.get("/reset-password/{token}", passwords::edit);
        route.post("/reset-password", passwords::update);
    });

    route.middleware(ValidateSignature).group(|route| {
        route.get("/invitations/{invitation}", invitations::show);
        route.post("/invitations/{invitation}", invitations::update);
        route.get("/invitations/{invitation}/login", invitation_logins::show);
    });

    let signed_in = (redirect_inertia_guests, Authenticate, record_audit_actor);
    route.middleware(signed_in).group(|route| {
        route.get("/", home::show);
        route.post("/logout", sessions::destroy);

        // No route may be `/{company}` alone: routes match before files in `public/`, so it would
        // catch `/favicon.ico` and send guests to login with the file as their intended URL.
        route
            .prefix("/{company}")
            .middleware(ensure_company_member)
            .scope_bindings()
            .group(|route| {
                route.get("/dashboard", dashboard::show);
                route.get("/settings/users", settings::users::index);
                route.post("/settings/users", settings::users::store);
                route.post("/settings/group-assignments", settings::group_assignments::store);
                route.get("/settings/users/{user}", settings::users::edit);
                route.put("/settings/users/{user}/groups", settings::user_groups::update);
                route.put("/settings/users/{user}/overrides", settings::user_overrides::update);

                route.get("/settings/audit", settings::audit_logs::index);

                route.get("/settings/groups", settings::groups::index);
                route.get("/settings/groups/create", settings::groups::create);
                route.post("/settings/groups", settings::groups::store);
                route.get("/settings/groups/{group}", settings::groups::edit);
                route.put("/settings/groups/{group}", settings::groups::update);
                route.delete("/settings/groups/{group}", settings::groups::destroy);
                route.post("/settings/groups/{group}/members", settings::group_members::store);
                route.delete(
                    "/settings/groups/{group}/members/{user}",
                    settings::group_members::destroy,
                );
            });
    });

    route
        .fallback(async || laravel::abort(404))
        .without_middleware::<PreventRequestForgery>();
}
