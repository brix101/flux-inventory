use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::http::middleware::{LimitUploads, PreventRequestForgery, Throttle, ValidateSignature};
use laravel::prelude::*;

use crate::http::handlers::approvers;
use crate::http::handlers::supplier_prices;
use crate::http::handlers::{attachment_files, attachment_removals, attachment_versions, attachments};
use crate::http::handlers::{
    categories, check_requests, dashboard, home, invitation_logins, invitations, location_archives, locations, notes,
    partner_archives, partner_company_archives, partner_exports, partner_searches, partner_settings, partners,
    passwords, product_archives, product_company_archives, product_exports, product_images, product_searches,
    product_settings, products, purchase_order_approvals, purchase_order_cancellations, purchase_order_drafts,
    purchase_order_exports, purchase_order_line_defaults, purchase_order_totals, purchase_orders, record_viewers,
    sessions, settings, stock_adjustments, stock_level_exports, stock_levels, stock_move_exports, stock_moves,
    stock_receipts, stock_transfers, units, warehouse_archives, warehouses,
};
use crate::http::handlers::{
    notification_bulk_reads, notification_counts, notification_previews, notification_reads, notifications,
};
use crate::http::handlers::{pricelist_archives, pricelists};
use crate::http::handlers::{purchase_order_closures, receipt_exports, receipts};
use crate::http::handlers::{
    requisition_approvals, requisition_cancellations, requisition_drafts, requisition_exports, requisition_orders,
    requisitions,
};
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

                route.get("/products", products::index);
                route.get("/products/create", products::create);
                route.get("/products/search", product_searches::index);
                route
                    .get("/products/export", product_exports::index)
                    .middleware(exports_limit());
                route.post("/products", products::store);
                // Products are shared: scoped through `Product::owner_company`, every company but
                // the owner would get a 404. The image is product columns, not a child record, so
                // its routes live here. Nothing here checks that a child belongs to its product,
                // so a child record's routes (notes in Sprint 12) go in their own
                // `scope_bindings()` group, or their handler checks the parent itself.
                route.without_scoped_bindings().group(|route| {
                    route.get("/products/{product}", products::edit);
                    route.put("/products/{product}", products::update);
                    route.put("/products/{product}/settings", product_settings::update);
                    route.post("/products/{product}/archive", product_archives::store);
                    route.delete("/products/{product}/archive", product_archives::destroy);
                    route.post("/products/{product}/company-archive", product_company_archives::store);
                    route.delete("/products/{product}/company-archive", product_company_archives::destroy);
                    route.post("/products/{product}/image", product_images::store);
                    route.delete("/products/{product}/image", product_images::destroy);
                    route.get("/products/{product}/image/{size}", product_images::show);
                    // A supplier price has no relationship to scope by (see `SupplierPrice`): the
                    // handlers check it belongs to the product.
                    route.post("/products/{product}/supplier-prices", supplier_prices::store);
                    route.put(
                        "/products/{product}/supplier-prices/{supplier_price}",
                        supplier_prices::update,
                    );
                    route.delete(
                        "/products/{product}/supplier-prices/{supplier_price}",
                        supplier_prices::destroy,
                    );
                });

                route.get("/contacts", partners::index);
                route.get("/contacts/create", partners::create);
                route.get("/contacts/search", partner_searches::index);
                route
                    .get("/contacts/export", partner_exports::index)
                    .middleware(exports_limit());
                route.post("/contacts", partners::store);
                // Contacts are shared like products: see the product group above.
                route.without_scoped_bindings().group(|route| {
                    route.get("/contacts/{partner}", partners::edit);
                    route.put("/contacts/{partner}", partners::update);
                    route.put("/contacts/{partner}/settings", partner_settings::update);
                    route.post("/contacts/{partner}/archive", partner_archives::store);
                    route.delete("/contacts/{partner}/archive", partner_archives::destroy);
                    route.post("/contacts/{partner}/company-archive", partner_company_archives::store);
                    route.delete("/contacts/{partner}/company-archive", partner_company_archives::destroy);
                });

                // Notes and Ask to check name their record by type and id, checked through
                // `records`, so a shared record's notes need no child route group.
                route
                    .post("/notes", notes::store)
                    .middleware(Throttle::per_minute(30).bucket("notes"));
                route
                    .post("/check-requests", check_requests::store)
                    .middleware(Throttle::per_minute(30).bucket("check-requests"));
                route
                    .get("/record-viewers", record_viewers::index)
                    .middleware(Throttle::per_minute(60).bucket("record-viewers"));
                // Who Request approval may pick, for a document named by type and id like the
                // record viewers.
                route
                    .get("/approvers", approvers::index)
                    .middleware(Throttle::per_minute(60).bucket("approvers"));

                // Attachments name their record by type and id like notes; `{attachment}` binds
                // through `Company::attachments`. Up to 10 files of 10 MB with a note.
                // Someone who may attach to nothing here is refused before the body is read.
                route.post("/attachments", attachments::store).middleware((
                    attachments::ensure_can_attach_here,
                    LimitUploads::megabytes(105),
                    Throttle::per_minute(10).bucket("attachments"),
                ));
                route.get("/attachments/{attachment}/{version}", attachment_versions::show);
                route
                    .post("/attachments/{attachment}/removal", attachment_removals::store)
                    .middleware(Throttle::per_minute(30).bucket("attachment-removals"));
                route
                    .delete("/attachments/{attachment}/file", attachment_files::destroy)
                    .middleware(Throttle::per_minute(30).bucket("attachment-files"));

                route.get("/notifications", notifications::index);
                route
                    .get("/notifications/count", notification_counts::show)
                    .middleware(Throttle::per_minute(120).bucket("notification-counts"));
                route
                    .get("/notifications/latest", notification_previews::index)
                    .middleware(Throttle::per_minute(60).bucket("notification-previews"));
                route.post("/notifications/read-all", notification_bulk_reads::store);
                // A notification belongs to a user, not to the company in the URL (the list shows
                // every company's), so it isn't scoped through `Company`; the handlers refuse
                // another user's with a 404.
                route.without_scoped_bindings().group(|route| {
                    route.get("/notifications/{notification}", notifications::show);
                    route.post("/notifications/{notification}/read", notification_reads::store);
                });

                route.get("/categories", categories::index);
                route.get("/categories/create", categories::create);
                route.post("/categories", categories::store);
                route.get("/categories/{category}", categories::edit);
                route.put("/categories/{category}", categories::update);
                route.delete("/categories/{category}", categories::destroy);

                route.get("/units", units::index);
                route.get("/units/create", units::create);
                route.post("/units", units::store);
                route.get("/units/{unit}", units::edit);
                route.put("/units/{unit}", units::update);
                route.delete("/units/{unit}", units::destroy);

                route.get("/stock", stock_levels::index);
                route
                    .get("/stock/export", stock_level_exports::index)
                    .middleware(exports_limit());
                route.get("/stock/moves", stock_moves::index);
                route
                    .get("/stock/moves/export", stock_move_exports::index)
                    .middleware(exports_limit());
                route.post("/stock/receipts", stock_receipts::store);
                route.post("/stock/adjustments", stock_adjustments::store);
                route.post("/stock/transfers", stock_transfers::store);

                route.get("/purchase-orders", purchase_orders::index);
                route
                    .get("/purchase-orders/export", purchase_order_exports::index)
                    .middleware(exports_limit());
                route.get("/purchase-orders/create", purchase_orders::create);
                route.get("/purchase-orders/line-defaults", purchase_order_line_defaults::show);
                route
                    .post("/purchase-orders/totals", purchase_order_totals::store)
                    .middleware(Throttle::per_minute(60).bucket("purchase-order-totals"));
                route.post("/purchase-orders", purchase_orders::store);
                // No delete: a cancelled PO keeps its number (decided 2026-12-10).
                route.get("/purchase-orders/{purchase_order}", purchase_orders::edit);
                route.put("/purchase-orders/{purchase_order}", purchase_orders::update);
                route.post(
                    "/purchase-orders/{purchase_order}/cancellation",
                    purchase_order_cancellations::store,
                );
                route.get("/purchase-orders/{purchase_order}/receipts/create", receipts::create);
                route
                    .post("/purchase-orders/{purchase_order}/receipts", receipts::store)
                    .middleware(Throttle::per_minute(30).bucket("receipts"));
                route.post(
                    "/purchase-orders/{purchase_order}/closure",
                    purchase_order_closures::store,
                );

                // Receipts are never edited or deleted (decided 2026-12-11).
                route.get("/receipts", receipts::index);
                route
                    .get("/receipts/export", receipt_exports::index)
                    .middleware(exports_limit());
                route.get("/receipts/{receipt}", receipts::show);
                // Approve at once or request (`POST`), decide (`PUT`), withdraw (`DELETE`), and Back
                // to draft: one count per user.
                route
                    .middleware(Throttle::per_minute(30).bucket("po-approvals"))
                    .group(|route| {
                        route.post("/purchase-orders/{purchase_order}/draft", purchase_order_drafts::store);
                        route.post(
                            "/purchase-orders/{purchase_order}/approval",
                            purchase_order_approvals::store,
                        );
                        route.put(
                            "/purchase-orders/{purchase_order}/approval",
                            purchase_order_approvals::update,
                        );
                        route.delete(
                            "/purchase-orders/{purchase_order}/approval",
                            purchase_order_approvals::destroy,
                        );
                    });

                // Requisitions (Sprint 17). The page, Cancel and Back to draft are built (A2); the
                // list and its export (A4), the approval steps (A3) and Create purchase orders (A5)
                // answer 404 until their slices land. No delete: a cancelled requisition keeps its
                // number.
                route.get("/requisitions", requisitions::index);
                route
                    .get("/requisitions/export", requisition_exports::index)
                    .middleware(exports_limit());
                route.get("/requisitions/create", requisitions::create);
                route.post("/requisitions", requisitions::store);
                route.get("/requisitions/{requisition}", requisitions::edit);
                route.put("/requisitions/{requisition}", requisitions::update);
                route.post("/requisitions/{requisition}/orders", requisition_orders::store);
                // Approve at once or request, decide, withdraw, Back to draft and Cancel: one count
                // per user.
                route
                    .middleware(Throttle::per_minute(30).bucket("requisition-approvals"))
                    .group(|route| {
                        route.post(
                            "/requisitions/{requisition}/cancellation",
                            requisition_cancellations::store,
                        );
                        route.post("/requisitions/{requisition}/draft", requisition_drafts::store);
                        route.post("/requisitions/{requisition}/approval", requisition_approvals::store);
                        route.put("/requisitions/{requisition}/approval", requisition_approvals::update);
                        route.delete("/requisitions/{requisition}/approval", requisition_approvals::destroy);
                    });

                // Pricelists (Sprint 17): every route answers 404 until slice B3 lands.
                route.get("/pricelists", pricelists::index);
                route.get("/pricelists/create", pricelists::create);
                route.post("/pricelists", pricelists::store);
                // Pricelists are shared like products: see the product group above.
                route.without_scoped_bindings().group(|route| {
                    route.get("/pricelists/{pricelist}", pricelists::edit);
                    route.put("/pricelists/{pricelist}", pricelists::update);
                    route.delete("/pricelists/{pricelist}", pricelists::destroy);
                    route.post("/pricelists/{pricelist}/archive", pricelist_archives::store);
                    route.delete("/pricelists/{pricelist}/archive", pricelist_archives::destroy);
                });

                route.get("/locations", locations::index);
                route.get("/locations/create", locations::create);
                route.post("/locations", locations::store);
                route.get("/locations/{location}", locations::edit);
                route.put("/locations/{location}", locations::update);
                route.delete("/locations/{location}", locations::destroy);
                route.post("/locations/{location}/archive", location_archives::store);
                route.delete("/locations/{location}/archive", location_archives::destroy);

                route.get("/warehouses/create", warehouses::create);
                route.post("/warehouses", warehouses::store);
                route.get("/warehouses/{warehouse}", warehouses::edit);
                route.put("/warehouses/{warehouse}", warehouses::update);
                route.post("/warehouses/{warehouse}/archive", warehouse_archives::store);
                route.delete("/warehouses/{warehouse}/archive", warehouse_archives::destroy);

                route.get("/settings/users", settings::users::index);
                route
                    .get("/settings/users/export", settings::user_exports::index)
                    .middleware(exports_limit());
                route.post("/settings/users", settings::users::store);
                route.post("/settings/group-assignments", settings::group_assignments::store);
                route.get("/settings/users/{user}", settings::users::edit);
                route.put("/settings/users/{user}/groups", settings::user_groups::update);
                route.put("/settings/users/{user}/overrides", settings::user_overrides::update);

                route.get("/settings/company", settings::company::edit);
                route.put("/settings/company", settings::company::update);

                // Settings → Taxes (Sprint 17): every route answers 404 until slice C2.
                route.get("/settings/taxes", settings::taxes::index);
                route.get("/settings/taxes/create", settings::taxes::create);
                route.post("/settings/taxes", settings::taxes::store);
                route.get("/settings/taxes/{tax}", settings::taxes::edit);
                route.put("/settings/taxes/{tax}", settings::taxes::update);

                route.get("/settings/audit", settings::audit_logs::index);
                route
                    .get("/settings/audit/export", settings::audit_exports::index)
                    .middleware(exports_limit());

                route.get("/settings/groups", settings::groups::index);
                route
                    .get("/settings/groups/export", settings::group_exports::index)
                    .middleware(exports_limit());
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

/// The Excel exports share one count per user: each runs a query of up to 10,000 rows.
fn exports_limit() -> Throttle {
    Throttle::per_minute(10).bucket("exports")
}
