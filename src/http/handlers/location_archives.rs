//! Archiving a location hides it from the pickers and the list; it still opens and keeps its
//! history and moves. The checks run on the locked row, inside the save.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use super::locations::{archive_blocker, lock};
use crate::access::Permission;
use crate::audit;
use crate::models::{Company, CompanyPolicy, Location, User, Warehouse};

/// Archives a location with no stock or reservations, never the main one (`locations:edit`).
pub async fn store(user: Authenticated<User>, company: Company, location: Location) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsEdit))
        .await?;

    let name = location.display_name().await?;
    audit::transaction(async || {
        let mut location = lock(location.id).await?;
        if let Some(reason) = archive_blocker(&location).await? {
            invalid!(location => reason);
        }
        if location.active {
            update!(location { active: false }).await?;
        }
        Ok(())
    })
    .await?;
    inertia::flash("toast", format!("Location {name} archived."))?;

    Ok(Redirect::back())
}

/// Restores an archived location in an active warehouse (`locations:edit`).
pub async fn destroy(user: Authenticated<User>, company: Company, location: Location) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsEdit))
        .await?;

    let name = location.display_name().await?;
    audit::transaction(async || {
        // The warehouse before its location, as archiving the warehouse locks them.
        let warehouse = Warehouse::query()
            .filter(Warehouse::id.eq(location.warehouse_id))
            .shared_lock()
            .first_or_fail()
            .await?;
        let mut location = lock(location.id).await?;
        if location.warehouse_id != warehouse.id {
            invalid!(location => "This location just moved to another warehouse. Reload and try again.");
        }
        if !warehouse.active {
            invalid!(location => format!("{} is archived. Restore the warehouse first.", warehouse.name));
        }
        if !location.active {
            update!(location { active: true }).await?;
        }
        Ok(())
    })
    .await?;
    inertia::flash("toast", format!("Location {name} restored."))?;

    Ok(Redirect::back())
}
