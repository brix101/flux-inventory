//! Sprint 8 Part B: Locations admin: warehouses, locations, archiving and deleting.

use crate::support::{
    assert_cannot_reach, entries, join, location, main_location, main_warehouse, page_history, product, put_in_groups,
    receive, two_companies,
};
use app::audit::FieldChange;
use std::collections::BTreeMap;

use app::access::{self, Permission};
use app::http::handlers::locations;
use app::models::{Company, Location, StockLevel, User, Warehouse};
use app::stock::{self, NewMove};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::json;

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old: old.map(str::to_owned),
        new: new.map(str::to_owned),
    }
}

/// A new Alpha member in the Inventory Manager group, which holds every `locations:*` permission.
async fn manager(company: &Company) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Ivy Manager", email: "ivy@manager.test" }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, &["inventory_manager"]).await?;
    Ok(user)
}

/// A new member of `company` in the Inventory User group: `locations:view` only.
async fn viewer(company: &Company) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Uma User", email: "uma@user.test" }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, &["inventory_user"]).await?;
    Ok(user)
}

async fn reload_location(location: &Location) -> laravel::Result<Location> {
    Location::find_or_fail(location.id).await
}

async fn reload_warehouse(warehouse: &Warehouse) -> laravel::Result<Warehouse> {
    Warehouse::find_or_fail(warehouse.id).await
}

/// A second warehouse of the company.
async fn warehouse(company: &Company, name: &str, code: &str) -> laravel::Result<Warehouse> {
    app::audit::transaction(async || {
        create!(Warehouse {
            company_id: company.id,
            name: name,
            code: code,
        })
        .await
    })
    .await
}

async fn archive_directly(location: &Location) -> laravel::Result<()> {
    let mut location = location.clone();
    app::audit::transaction(async || {
        update!(location { active: false }).await?;
        Ok(())
    })
    .await
}

// --- List ---------------------------------------------------------------------------------

#[laravel::test]
async fn the_list_shows_locations_grouped_by_warehouse(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = viewer(&s.alpha).await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    location(&s.alpha, &north, "Dock").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &shelf, "10", "1.00").await?;

    let response = app.get("/alpha/locations").acting_as(&user).await;
    let page = response.assert_ok().assert_inertia();
    page.component("locations/Index")
        .has_count("locations.data", 3)
        .equals("locations.data.0.fullName", "WH/Stock")
        .equals("locations.data.0.isMain", true)
        .equals("locations.data.0.productCount", 0)
        .equals("locations.data.1.fullName", "WH/Shelf A")
        .equals("locations.data.1.active", true)
        .equals("locations.data.1.productCount", 1)
        .equals("locations.data.1.groupKey", wh.id.to_string())
        .equals("locations.data.2.fullName", "NW/Dock")
        .has_count("groups", 2)
        .equals("groups.0.label", "Main warehouse (WH)")
        .equals("groups.0.count", 2)
        .equals("groups.1.label", "North (NW)")
        .equals("groups.1.count", 1)
        .has_count("warehouses", 2)
        .equals("warehouses.1.code", "NW")
        .equals("warehouses.1.locationCount", 1);

    app.get(format!("/alpha/locations?warehouse={}", north.id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("locations.data", 1)
        .equals("locations.data.0.name", "Dock");
    app.get("/alpha/locations?search=shelf")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("locations.data", 1)
        .equals("filters.search", "shelf");

    Ok(())
}

#[laravel::test]
async fn archived_locations_show_only_with_the_status_filter(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = viewer(&s.alpha).await?;
    let wh = main_warehouse(&s.alpha).await?;
    let old = location(&s.alpha, &wh, "Old shelf").await?;
    archive_directly(&old).await?;

    app.get("/alpha/locations")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("locations.data", 1)
        .equals("locations.data.0.name", "Stock");
    app.get("/alpha/locations?status=archived")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("locations.data", 1)
        .equals("locations.data.0.name", "Old shelf")
        .equals("locations.data.0.active", false)
        .equals("groups.0.label", "Main warehouse (WH)")
        .equals("groups.0.count", 1);
    app.get("/alpha/locations?status=all")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("locations.data", 2);

    Ok(())
}

#[laravel::test]
async fn alphas_list_never_shows_betas_locations(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = viewer(&s.alpha).await?;
    let beta_wh = main_warehouse(&s.beta).await?;
    location(&s.beta, &beta_wh, "Beta shelf").await?;
    warehouse(&s.beta, "Beta north", "BN").await?;

    let response = app.get("/alpha/locations?status=all").acting_as(&user).await;
    let page = response.assert_ok().assert_inertia();
    page.has_count("locations.data", 1)
        .equals("locations.data.0.fullName", "WH/Stock")
        .has_count("warehouses", 1);

    // Beta's warehouse id as a filter shows nothing of Beta's.
    app.get(format!("/alpha/locations?warehouse={}", beta_wh.id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("locations.data", 0);

    Ok(())
}

#[laravel::test]
async fn viewing_locations_needs_locations_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_own"]).await?;
    let stock = main_location(&s.alpha).await?;
    let wh = main_warehouse(&s.alpha).await?;

    for url in [
        "/alpha/locations".to_owned(),
        format!("/alpha/locations/{}", stock.id),
        format!("/alpha/warehouses/{}", wh.id),
    ] {
        app.get(url).acting_as(&s.alpha_user).await.assert_forbidden();
    }

    let user = viewer(&s.alpha).await?;
    app.get(format!("/alpha/locations/{}", stock.id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("locations/Form")
        .equals("location.fullName", "WH/Stock")
        .equals("location.isMain", true)
        .equals("location.used", false);
    app.get(format!("/alpha/warehouses/{}", wh.id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("warehouses/Form")
        .equals("warehouse.code", "WH")
        .has_count("locations", 1);

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_cannot_reach_betas_locations(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha).await?;
    let beta_stock = main_location(&s.beta).await?;
    let beta_wh = main_warehouse(&s.beta).await?;

    assert_cannot_reach(&app, &user, &format!("/beta/locations/{}", beta_stock.id)).await;
    assert_cannot_reach(&app, &user, &format!("/beta/warehouses/{}", beta_wh.id)).await;
    assert_cannot_reach(&app, &user, "/beta/locations").await;
    // Beta's ids under Alpha's URLs aren't found through Alpha.
    assert_cannot_reach(&app, &user, &format!("/alpha/locations/{}", beta_stock.id)).await;
    assert_cannot_reach(&app, &user, &format!("/alpha/warehouses/{}", beta_wh.id)).await;

    let shelf = location(&s.beta, &beta_wh, "Beta shelf").await?;
    let status = app
        .post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .status()
        .as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    let status = app
        .delete(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .status()
        .as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    assert!(reload_location(&shelf).await?.active);

    Ok(())
}

// --- Creating -----------------------------------------------------------------------------

#[laravel::test]
async fn a_manager_adds_a_warehouse_and_a_location(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha).await?;

    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "North", "code": "nw2" }))
        .await
        .assert_redirect();
    let north = Warehouse::query()
        .filter(Warehouse::company_id.eq(s.alpha.id) & Warehouse::code.eq("NW2"))
        .first_or_fail()
        .await?;
    assert_eq!(north.name, "North");
    assert!(north.active);

    // It comes with its own Stock location (the user's decision), an ordinary one.
    let own_stock = Location::query()
        .filter(Location::warehouse_id.eq(north.id))
        .get()
        .await?;
    assert_eq!(own_stock.len(), 1);
    assert_eq!(own_stock[0].display_name().await?, "NW2/Stock");
    assert!(own_stock[0].active);
    assert!(!own_stock[0].is_main, "the company keeps its one main location");
    let created = entries("location", own_stock[0].id).await?;
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].event, "created");
    assert_eq!(created[0].user_id, Some(user.id));

    app.post("/alpha/locations")
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Dock" }))
        .await
        .assert_redirect();
    let dock = Location::query()
        .filter(Location::warehouse_id.eq(north.id) & Location::name.eq("Dock"))
        .first_or_fail()
        .await?;
    assert_eq!(dock.company_id, s.alpha.id);
    assert_eq!(dock.display_name().await?, "NW2/Dock");
    assert!(!dock.is_main);

    let created = entries("location", dock.id).await?;
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].event, "created");
    assert_eq!(created[0].company_id, Some(s.alpha.id));
    assert!(created[0].changes.0.contains(&change("Warehouse", None, Some("North"))));
    let created = entries("warehouse", north.id).await?;
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].event, "created");

    Ok(())
}

#[laravel::test]
async fn creating_needs_locations_create(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = viewer(&s.alpha).await?;
    let wh = main_warehouse(&s.alpha).await?;

    app.get("/alpha/locations/create")
        .acting_as(&user)
        .await
        .assert_forbidden();
    app.get("/alpha/warehouses/create")
        .acting_as(&user)
        .await
        .assert_forbidden();
    app.post("/alpha/locations")
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "Shelf A" }))
        .await
        .assert_forbidden();
    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "North", "code": "NW" }))
        .await
        .assert_forbidden();
    assert_eq!(
        Location::query()
            .filter(Location::company_id.eq(s.alpha.id))
            .count()
            .await?,
        1
    );
    assert_eq!(
        Warehouse::query()
            .filter(Warehouse::company_id.eq(s.alpha.id))
            .count()
            .await?,
        1
    );

    let manager = manager(&s.alpha).await?;
    app.get("/alpha/locations/create")
        .acting_as(&manager)
        .await
        .assert_ok()
        .assert_inertia()
        .component("locations/Form")
        .has_count("warehouses", 1);
    app.get("/alpha/warehouses/create")
        .acting_as(&manager)
        .await
        .assert_ok()
        .assert_inertia()
        .component("warehouses/Form");

    Ok(())
}

#[laravel::test]
async fn duplicate_names_and_codes_are_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha).await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    location(&s.alpha, &wh, "Shelf A").await?;

    app.post("/alpha/locations")
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "SHELF a" }))
        .await
        .assert_invalid(&["name"]);
    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "Another", "code": "NW" }))
        .await
        .assert_invalid(&["code"]);
    for bad in ["", "TOOLONGCO", "N-W", "N W"] {
        app.post("/alpha/warehouses")
            .acting_as(&user)
            .json(json!({ "name": "Another", "code": bad }))
            .await
            .assert_invalid(&["code"]);
    }

    // The same name in another warehouse, and the same code in another company, are fine.
    app.post("/alpha/locations")
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Shelf A" }))
        .await
        .assert_redirect();
    let beta_manager = create!(User::factory() { name: "Bo Manager", email: "bo@manager.test" }).await?;
    join(&s.beta, &beta_manager).await?;
    put_in_groups(&s.beta, &beta_manager, &["inventory_manager"]).await?;
    app.post("/beta/warehouses")
        .acting_as(&beta_manager)
        .json(json!({ "name": "North", "code": "NW" }))
        .await
        .assert_redirect();

    // Renaming into a clash is refused too.
    let shelf_b = location(&s.alpha, &wh, "Shelf B").await?;
    app.put(format!("/alpha/locations/{}", shelf_b.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "shelf a" }))
        .await
        .assert_invalid(&["name"]);
    app.put(format!("/alpha/warehouses/{}", north.id))
        .acting_as(&user)
        .json(json!({ "name": "North", "code": "WH" }))
        .await
        .assert_invalid(&["code"]);

    Ok(())
}

#[laravel::test]
async fn a_location_is_added_only_to_this_companys_active_warehouse(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha).await?;
    let beta_wh = main_warehouse(&s.beta).await?;
    let mut north = warehouse(&s.alpha, "North", "NW").await?;
    app::audit::transaction(async || {
        update!(north { active: false }).await?;
        Ok(())
    })
    .await?;

    for warehouse_id in [beta_wh.id, north.id, 999_999] {
        app.post("/alpha/locations")
            .acting_as(&user)
            .json(json!({ "warehouse_id": warehouse_id, "name": "Sneaky" }))
            .await
            .assert_invalid(&["warehouse_id"]);
    }
    assert!(!Location::query().filter(Location::name.eq("Sneaky")).exists().await?);

    Ok(())
}

// --- Renaming and moving ------------------------------------------------------------------

#[laravel::test]
async fn renaming_writes_history_and_needs_locations_edit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let user = viewer(&s.alpha).await?;

    app.put(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "Shelf Z" }))
        .await
        .assert_forbidden();
    app.put(format!("/alpha/warehouses/{}", wh.id))
        .acting_as(&user)
        .json(json!({ "name": "Central", "code": "WH" }))
        .await
        .assert_forbidden();

    let manager = manager(&s.alpha).await?;
    app.put(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&manager)
        .json(json!({ "warehouse_id": wh.id, "name": "Shelf Z" }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/warehouses/{}", wh.id))
        .acting_as(&manager)
        .json(json!({ "name": "Central", "code": "CW" }))
        .await
        .assert_redirect();

    assert_eq!(reload_location(&shelf).await?.display_name().await?, "CW/Shelf Z");
    let logs = entries("location", shelf.id).await?;
    let rename = logs.last().expect("the rename is logged");
    assert_eq!(rename.event, "updated");
    assert_eq!(rename.changes.0, vec![change("Name", Some("Shelf A"), Some("Shelf Z"))]);
    let logs = entries("warehouse", wh.id).await?;
    let rename = logs.last().expect("the rename is logged");
    assert_eq!(
        rename.changes.0,
        vec![
            change("Name", Some("Main warehouse"), Some("Central")),
            change("Code", Some("WH"), Some("CW")),
        ]
    );

    let history = page_history(&app, &manager, format!("/alpha/locations/{}", shelf.id)).await;
    assert!(!history.is_empty(), "the location page shows its history");
    let history = page_history(&app, &manager, format!("/alpha/warehouses/{}", wh.id)).await;
    assert!(!history.is_empty(), "the warehouse page shows its history");

    Ok(())
}

#[laravel::test]
async fn a_location_moves_to_another_warehouse_only_while_never_used(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha).await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let fresh = location(&s.alpha, &wh, "Fresh").await?;
    let used = location(&s.alpha, &wh, "Used").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &used, "1", "1.00").await?;

    app.put(format!("/alpha/locations/{}", fresh.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Fresh" }))
        .await
        .assert_redirect();
    assert_eq!(reload_location(&fresh).await?.warehouse_id, north.id);
    let logs = entries("location", fresh.id).await?;
    assert_eq!(
        logs.last().unwrap().changes.0,
        vec![change("Warehouse", Some("Main warehouse"), Some("North"))]
    );

    app.put(format!("/alpha/locations/{}", used.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Used" }))
        .await
        .assert_invalid(&["warehouse_id"]);
    assert_eq!(reload_location(&used).await?.warehouse_id, wh.id);

    // The main location stays in the main warehouse; Beta's warehouse is never a target.
    let stock = main_location(&s.alpha).await?;
    app.put(format!("/alpha/locations/{}", stock.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Stock" }))
        .await
        .assert_invalid(&["warehouse_id"]);
    let beta_wh = main_warehouse(&s.beta).await?;
    app.put(format!("/alpha/locations/{}", fresh.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": beta_wh.id, "name": "Fresh" }))
        .await
        .assert_invalid(&["warehouse_id"]);

    Ok(())
}

// --- Archiving ----------------------------------------------------------------------------

#[laravel::test]
async fn archiving_needs_locations_edit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let user = viewer(&s.alpha).await?;

    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert!(reload_location(&shelf).await?.active);

    let manager = manager(&s.alpha).await?;
    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!reload_location(&shelf).await?.active);

    let fresh = viewer_two(&s.alpha).await?;
    app.delete(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&fresh)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.delete(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(reload_location(&shelf).await?.active);

    let events: Vec<String> = entries("location", shelf.id)
        .await?
        .into_iter()
        .map(|log| log.event)
        .collect();
    assert_eq!(events, ["created", "location.archived", "location.restored"]);

    Ok(())
}

/// Permissions load once per request and a test counts as one, so each case gets its own user.
async fn viewer_two(company: &Company) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Vic Viewer", email: "vic@viewer.test" }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, &["inventory_user"]).await?;
    Ok(user)
}

#[laravel::test]
async fn the_main_location_can_never_be_archived(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha).await?;
    let stock = main_location(&s.alpha).await?;

    app.post(format!("/alpha/locations/{}/archive", stock.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["location"]);
    assert!(reload_location(&stock).await?.active);

    Ok(())
}

#[laravel::test]
async fn a_location_with_stock_or_reserved_cannot_be_archived(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha).await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let other = location(&s.alpha, &wh, "Shelf B").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &shelf, "5", "1.00").await?;

    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["location"]);
    assert!(reload_location(&shelf).await?.active);

    // Emptied, it can be archived, though it was used.
    stock::apply(
        &s.alpha,
        vec![NewMove::transfer(
            bolt.id,
            shelf.id,
            other.id,
            "5".parse::<Decimal>().unwrap(),
        )],
    )
    .await?;
    // Reserved stock (Sprint 16) is on hand too (reserved <= quantity): refused as well.
    let mut level = StockLevel::query()
        .filter(StockLevel::location_id.eq(other.id))
        .first_or_fail()
        .await?;
    update!(level {
        reserved: "2".parse::<Decimal>().unwrap()
    })
    .await?;

    app.post(format!("/alpha/locations/{}/archive", other.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["location"]);
    assert!(reload_location(&other).await?.active);

    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!reload_location(&shelf).await?.active);

    Ok(())
}

#[laravel::test]
async fn a_warehouse_is_archived_only_once_its_locations_are(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let dock = location(&s.alpha, &north, "Dock").await?;

    app.post(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["warehouse"]);
    assert!(reload_warehouse(&north).await?.active);

    archive_directly(&dock).await?;
    app.post(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!reload_warehouse(&north).await?.active);
    let logs = entries("warehouse", north.id).await?;
    assert_eq!(logs.last().unwrap().event, "warehouse.archived");

    // Its locations can't come back before it does.
    app.delete(format!("/alpha/locations/{}/archive", dock.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["location"]);
    assert!(!reload_location(&dock).await?.active);

    app.delete(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(reload_warehouse(&north).await?.active);
    assert_eq!(
        entries("warehouse", north.id).await?.last().unwrap().event,
        "warehouse.restored"
    );

    // The main warehouse holds the main location, so it never is.
    let wh = main_warehouse(&s.alpha).await?;
    app.post(format!("/alpha/warehouses/{}/archive", wh.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["warehouse"]);
    assert!(reload_warehouse(&wh).await?.active);

    Ok(())
}

// --- Deleting -----------------------------------------------------------------------------

#[laravel::test]
async fn only_a_location_never_used_can_be_deleted(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha).await?;
    let wh = main_warehouse(&s.alpha).await?;
    let fresh = location(&s.alpha, &wh, "Fresh").await?;
    let used = location(&s.alpha, &wh, "Used").await?;
    let other = location(&s.alpha, &wh, "Other").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &used, "3", "1.00").await?;
    // Emptied again: it was still used.
    stock::apply(
        &s.alpha,
        vec![NewMove::transfer(
            bolt.id,
            used.id,
            other.id,
            "3".parse::<Decimal>().unwrap(),
        )],
    )
    .await?;

    app.delete(format!("/alpha/locations/{}", used.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["location"]);
    assert!(Location::query().filter(Location::id.eq(used.id)).exists().await?);

    let stock = main_location(&s.alpha).await?;
    app.delete(format!("/alpha/locations/{}", stock.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["location"]);

    app.delete(format!("/alpha/locations/{}", fresh.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!Location::query().filter(Location::id.eq(fresh.id)).exists().await?);
    let logs = entries("location", fresh.id).await?;
    assert_eq!(logs.last().unwrap().event, "deleted");

    Ok(())
}

#[laravel::test]
async fn deleting_needs_locations_delete(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let wh = main_warehouse(&s.alpha).await?;
    let fresh = location(&s.alpha, &wh, "Fresh").await?;
    let user = viewer(&s.alpha).await?;

    app.delete(format!("/alpha/locations/{}", fresh.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert!(Location::query().filter(Location::id.eq(fresh.id)).exists().await?);

    Ok(())
}

#[laravel::test]
async fn a_new_warehouse_archives_only_once_its_own_stock_location_is(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha).await?;
    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "North", "code": "NW" }))
        .await
        .assert_redirect();
    let north = Warehouse::query()
        .filter(Warehouse::company_id.eq(s.alpha.id) & Warehouse::code.eq("NW"))
        .first_or_fail()
        .await?;
    let own_stock = Location::query()
        .filter(Location::warehouse_id.eq(north.id))
        .first_or_fail()
        .await?;

    app.post(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["warehouse"]);
    assert!(reload_warehouse(&north).await?.active);

    app.post(format!("/alpha/locations/{}/archive", own_stock.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    app.post(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!reload_warehouse(&north).await?.active);

    Ok(())
}

/// The form was loaded while the location sat in one warehouse; before the save locks the row,
/// another save moves it. The save is refused rather than overwriting the move unseen. (A test
/// request always binds a fresh row, so this calls the save with the row as first loaded.)
#[laravel::test]
async fn a_save_based_on_a_location_moved_meanwhile_is_refused(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let loaded = shelf.clone();

    let mut moved = shelf.clone();
    app::audit::transaction(async || {
        update!(moved { warehouse_id: north.id }).await?;
        Ok(())
    })
    .await?;

    let error = locations::save(&s.alpha, &loaded, "Shelf Z", wh.id)
        .await
        .expect_err("refused");
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("not a validation error: {error}"));
    let (field, messages) = invalid.errors().first().expect("an error");
    assert_eq!(field, "location");
    assert_eq!(messages[0], "This location just changed; reload and try again.");
    let reloaded = reload_location(&shelf).await?;
    assert_eq!(reloaded.warehouse_id, north.id, "the other save's move stands");
    assert_eq!(reloaded.name, "Shelf A");

    // Loaded fresh, the same save goes through.
    locations::save(&s.alpha, &reloaded, "Shelf Z", north.id).await?;
    assert_eq!(reload_location(&shelf).await?.name, "Shelf Z");

    Ok(())
}

#[laravel::test]
async fn products_in_stock_need_stock_levels_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &shelf, "4", "1.00").await?;

    // `locations:view` alone, without `stock-levels:view`.
    let blind = create!(User::factory() { name: "Lou Locations", email: "lou@locations.test" }).await?;
    join(&s.alpha, &blind).await?;
    let overrides = BTreeMap::from([(Permission::LocationsView, true)]);
    app::audit::transaction(async || access::set_overrides(&s.alpha, &blind, &overrides).await).await?;

    let response = app.get("/alpha/locations?search=Shelf").acting_as(&blind).await;
    response
        .assert_ok()
        .assert_inertia()
        .has_count("locations.data", 1)
        .missing("locations.data.0.productCount");
    let response = app
        .get(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&blind)
        .await;
    response
        .assert_ok()
        .assert_inertia()
        .missing("location.productCount")
        .equals("location.used", true);

    let seer = viewer(&s.alpha).await?;
    let response = app.get(format!("/alpha/locations/{}", shelf.id)).acting_as(&seer).await;
    response.assert_ok().assert_inertia().equals("location.productCount", 1);

    Ok(())
}

#[laravel::test]
async fn a_search_over_100_characters_is_cut_not_dropped(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = viewer(&s.alpha).await?;
    let wh = main_warehouse(&s.alpha).await?;
    let long_name = "x".repeat(97);
    location(&s.alpha, &wh, &long_name).await?;
    location(&s.alpha, &wh, "Dock").await?;

    // The first 100 characters are "WH/" and the 97 x's; the rest would match nothing.
    let search = format!("WH/{long_name}{}", "z".repeat(50));
    let response = app
        .get(format!("/alpha/locations?search={search}"))
        .acting_as(&user)
        .await;
    let page = response.assert_ok().assert_inertia();
    let rows = page.prop("locations.data").expect("rows").as_array().unwrap().clone();

    let names: Vec<&str> = rows.iter().map(|row| row["fullName"].as_str().unwrap()).collect();
    assert_eq!(names, vec![format!("WH/{long_name}")]);

    Ok(())
}

#[laravel::test]
async fn search_matches_the_full_name_and_the_warehouse_code(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = viewer(&s.alpha).await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    location(&s.alpha, &wh, "Shelf A").await?;
    location(&s.alpha, &north, "Dock").await?;
    location(&s.alpha, &north, "Gate").await?;

    let names = |page: &serde_json::Value| -> Vec<String> {
        page.as_array()
            .unwrap()
            .iter()
            .map(|row| row["fullName"].as_str().unwrap().to_owned())
            .collect()
    };
    for (term, expected) in [
        ("WH/Sh", vec!["WH/Shelf A"]),
        ("nw", vec!["NW/Dock", "NW/Gate"]),
        ("w/do", vec!["NW/Dock"]),
        ("shelf", vec!["WH/Shelf A"]),
        ("100%", vec![]),
    ] {
        let response = app
            .get(format!("/alpha/locations?search={}", term.replace('%', "%25")))
            .acting_as(&user)
            .await;
        let page = response.assert_ok().assert_inertia();
        let rows = page.prop("locations.data").expect("rows");
        assert_eq!(names(rows), expected, "search {term}");
    }

    Ok(())
}
