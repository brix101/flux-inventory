//! All integration tests in one binary: one link per source change instead of one per file.
//! Run one module with `cargo test --test it <module>::`.

mod support;

mod access;
mod api;
mod app_version;
mod audit;
mod audit_shared;
mod auth;
mod catalog_edges;
mod catalog_guards;
mod catalog_history;
mod catalog_lists;
mod catalog_permissions;
mod categories;
mod companies;
mod exports;
mod exports_edges;
mod history;
mod invitations;
mod lists;
mod locations;
mod locations_edges;
mod money;
mod numbering;
mod product_images;
mod product_images_edges;
mod product_searches;
mod products;
mod seeding;
mod settings_exports;
mod shell;
mod stock_engine;
mod stock_engine_edges;
mod stock_lists;
mod stock_locks;
mod stock_operations;
mod stock_product_page;
mod stock_product_page_edges;
mod stock_screens_edges;
mod units;
