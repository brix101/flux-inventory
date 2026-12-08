//! A company's warehouses. Each has a code (1-8 capital letters or digits, unique in the company)
//! that starts its locations' names ("WH/Shelf A").

use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{ValidatesRequest, invalid};
use serde::Serialize;

use super::locations::{may, writing_permission};
use crate::access::Permission;
use crate::audit;
use crate::models::{Company, CompanyPolicy, Location, User, Warehouse};
use crate::unique::explain_unique_violation;

#[laravel::input]
pub struct WarehouseForm {
    #[validate(required, max_length(100))]
    name: String,
    #[transform(uppercase)]
    #[validate(
        required,
        regex(r"\A[A-Z0-9]{1,8}\z").message("The code is 1 to 8 capital letters or digits, such as WH or NW2.")
    )]
    code: String,
}

/// Creating needs `locations:create`, changing `locations:edit`; refused before the form is read.
impl ValidatesRequest for WarehouseForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        may(request, writing_permission(request)).await
    }
}

/// A warehouse's page (`WarehouseDetail` in `types/locations.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WarehouseDetail {
    id: i64,
    name: String,
    code: String,
    active: bool,
    /// Holds the company's main location.
    is_main: bool,
    /// Why it can't be archived now, or None.
    archive_blocker: Option<String>,
}

/// One of a warehouse's locations, on its page (`WarehouseLocation`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WarehouseLocation {
    id: i64,
    full_name: String,
    active: bool,
    is_main: bool,
}

pub async fn create(user: Authenticated<User>, company: Company) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsCreate))
        .await?;

    Ok(inertia::render(
        "warehouses/Form",
        props! {
            "company" => company,
            "warehouse" => None::<WarehouseDetail>,
            "locations" => Vec::<WarehouseLocation>::new(),
        },
    ))
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<WarehouseForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsCreate))
        .await?;
    ensure_unique_code(&company, &form, None).await?;

    // Like Odoo, it comes with its own "Stock" location, an ordinary one (not the company's main).
    let saved = audit::transaction(async || {
        let warehouse = create!(Warehouse {
            company_id: company.id,
            name: &form.name,
            code: &form.code,
        })
        .await?;
        create!(Location {
            company_id: company.id,
            warehouse_id: warehouse.id,
            name: Location::MAIN_NAME,
        })
        .await?;
        Ok(warehouse)
    })
    .await;
    let warehouse = explain_unique_violation(saved, async || ensure_unique_code(&company, &form, None).await).await?;

    inertia::flash(
        "toast",
        format!(
            "Warehouse {} created with its location {}/{}.",
            warehouse.name,
            warehouse.code,
            Location::MAIN_NAME
        ),
    )?;

    Ok(Redirect::to(format!("/{}/warehouses/{}", company.code, warehouse.id)))
}

pub async fn edit(user: Authenticated<User>, company: Company, warehouse: Warehouse) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsView))
        .await?;

    let locations = Location::query()
        .filter(Location::warehouse_id.eq(warehouse.id))
        .order_by(Location::is_main.desc())
        .order_by(Location::name)
        .order_by(Location::id)
        .get()
        .await?;
    let detail = WarehouseDetail {
        is_main: locations.iter().any(|location| location.is_main),
        archive_blocker: archive_blocker(&locations),
        id: warehouse.id,
        name: warehouse.name.clone(),
        code: warehouse.code.clone(),
        active: warehouse.active,
    };
    let locations: Vec<WarehouseLocation> = locations
        .into_iter()
        .map(|location| WarehouseLocation {
            full_name: location.full_name(&warehouse.code),
            id: location.id,
            active: location.active,
            is_main: location.is_main,
        })
        .collect();
    let (company_id, warehouse_id) = (company.id, warehouse.id);

    Ok(inertia::render(
        "warehouses/Form",
        props! {
            "history" => inertia::defer(async move || audit::history(company_id, "warehouse", warehouse_id).await).rescue(),
            "company" => company,
            "warehouse" => Some(detail),
            "locations" => locations,
        },
    ))
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    warehouse: Warehouse,
    Valid(form): Valid<WarehouseForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::LocationsEdit))
        .await?;
    let warehouse_id = warehouse.id;
    ensure_unique_code(&company, &form, Some(warehouse_id)).await?;

    let saved = audit::transaction(async || {
        let mut warehouse = Warehouse::query()
            .filter(Warehouse::id.eq(warehouse.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        update!(warehouse {
            name: &form.name,
            code: &form.code,
        })
        .await?;
        Ok(warehouse)
    })
    .await;
    let warehouse = explain_unique_violation(saved, async || {
        ensure_unique_code(&company, &form, Some(warehouse_id)).await
    })
    .await?;

    inertia::flash("toast", format!("Warehouse {} saved.", warehouse.name))?;

    Ok(Redirect::back())
}

/// Why a warehouse with these locations can't be archived: it holds the main location, or some
/// of its locations are still active.
pub(super) fn archive_blocker(locations: &[Location]) -> Option<String> {
    if locations.iter().any(|location| location.is_main) {
        return Some("It holds the main location, so it can't be archived.".to_owned());
    }
    let active = locations.iter().filter(|location| location.active).count();
    match active {
        0 => None,
        1 => Some("Archive its last active location first.".to_owned()),
        n => Some(format!("Archive its {n} active locations first.")),
    }
}

/// Codes are unique in the company; the unique index is the last guard.
async fn ensure_unique_code(company: &Company, form: &WarehouseForm, except: Option<i64>) -> laravel::Result<()> {
    let taken = Warehouse::query()
        .filter(Warehouse::company_id.eq(company.id) & Warehouse::code.eq(form.code.as_str()))
        .filter(Warehouse::id.ne(except.unwrap_or(0)))
        .exists()
        .await?;
    if taken {
        invalid!(code => "Another warehouse of this company already has this code.");
    }
    Ok(())
}
