//! Archiving a warehouse, once all its locations are archived. The main warehouse holds the main
//! location, which is never archived, so it never is either.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use super::warehouses::archive_blocker;
use crate::access::Permission;
use crate::audit;
use crate::models::{Company, CompanyPolicy, Location, User, Warehouse};

/// Archives a warehouse once all its locations are (`locations:edit`).
pub async fn store(user: Authenticated<User>, company: Company, warehouse: Warehouse) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsEdit))
        .await?;

    let name = warehouse.name.clone();
    audit::transaction(async || {
        // The warehouse, then its locations in id order: a location restored or moved in locks
        // the warehouse first, and a stock move holds its locations `FOR SHARE`.
        let mut warehouse = lock(warehouse.id).await?;
        let locations = Location::query()
            .filter(Location::warehouse_id.eq(warehouse.id))
            .order_by(Location::id)
            .lock_for_update()
            .get()
            .await?;
        if let Some(reason) = archive_blocker(&locations) {
            invalid!(warehouse => reason);
        }
        if warehouse.active {
            update!(warehouse { active: false }).await?;
        }
        Ok(())
    })
    .await?;
    inertia::flash("toast", format!("Warehouse {name} archived."))?;

    Ok(Redirect::back())
}

/// Restores an archived warehouse; its locations stay archived until restored one by one
/// (`locations:edit`).
pub async fn destroy(user: Authenticated<User>, company: Company, warehouse: Warehouse) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsEdit))
        .await?;

    let name = warehouse.name.clone();
    audit::transaction(async || {
        let mut warehouse = lock(warehouse.id).await?;
        if !warehouse.active {
            update!(warehouse { active: true }).await?;
        }
        Ok(())
    })
    .await?;
    inertia::flash("toast", format!("Warehouse {name} restored."))?;

    Ok(Redirect::back())
}

async fn lock(warehouse_id: i64) -> laravel::Result<Warehouse> {
    Warehouse::query()
        .filter(Warehouse::id.eq(warehouse_id))
        .lock_for_update()
        .first_or_fail()
        .await
}
