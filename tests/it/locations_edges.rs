//! Sprint 8 Part B, tester's edges: each `locations:*` permission on its own, every write route
//! across companies, odd input, the archive and delete rules, history and the list.

use std::collections::BTreeMap;

use crate::support::{
    assert_cannot_reach, entries, join, location, main_location, main_warehouse, page_history, product, put_in_groups,
    receive, two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::models::{AuditLog, Company, Location, StockLevel, User, Warehouse};
use app::stock::{self, NewMove};
use laravel::db;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// A new member of `company` in `groups`, plus these permissions granted one by one.
async fn member(company: &Company, email: &str, groups: &[&str], grants: &[Permission]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Tess Tester", email: email }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, groups).await?;
    if !grants.is_empty() {
        let overrides: BTreeMap<Permission, bool> = grants.iter().map(|p| (*p, true)).collect();
        audit::transaction(async || access::set_overrides(company, &user, &overrides).await).await?;
    }
    Ok(user)
}

async fn manager(company: &Company, email: &str) -> laravel::Result<User> {
    member(company, email, &["inventory_manager"], &[]).await
}

async fn warehouse(company: &Company, name: &str, code: &str) -> laravel::Result<Warehouse> {
    audit::transaction(async || {
        create!(Warehouse {
            company_id: company.id,
            name: name,
            code: code,
        })
        .await
    })
    .await
}

async fn archive_location(location: &Location) -> laravel::Result<()> {
    let mut location = location.clone();
    audit::transaction(async || {
        update!(location { active: false }).await?;
        Ok(())
    })
    .await
}

async fn archive_warehouse(warehouse: &Warehouse) -> laravel::Result<()> {
    let mut warehouse = warehouse.clone();
    audit::transaction(async || {
        update!(warehouse { active: false }).await?;
        Ok(())
    })
    .await
}

async fn reload_location(location: &Location) -> laravel::Result<Location> {
    Location::find_or_fail(location.id).await
}

async fn reload_warehouse(warehouse: &Warehouse) -> laravel::Result<Warehouse> {
    Warehouse::find_or_fail(warehouse.id).await
}

async fn exists(location: &Location) -> laravel::Result<bool> {
    Location::query().filter(Location::id.eq(location.id)).exists().await
}

async fn all_entries() -> laravel::Result<u64> {
    AuditLog::query().count().await
}

fn is_refused(status: u16) -> bool {
    status == 403 || status == 404
}

// --- Permissions --------------------------------------------------------------------------

#[laravel::test]
async fn locations_create_alone_adds_but_never_changes(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let user = member(
        &s.alpha,
        "c@t.test",
        &["inventory_user"],
        &[Permission::LocationsCreate],
    )
    .await?;

    app.get("/alpha/locations/create").acting_as(&user).await.assert_ok();
    app.get("/alpha/warehouses/create").acting_as(&user).await.assert_ok();
    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "North", "code": "NW" }))
        .await
        .assert_redirect();
    app.post("/alpha/locations")
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "Shelf B" }))
        .await
        .assert_redirect();

    app.put(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "Renamed" }))
        .await
        .assert_forbidden();
    app.put(format!("/alpha/warehouses/{}", wh.id))
        .acting_as(&user)
        .json(json!({ "name": "Renamed", "code": "WH" }))
        .await
        .assert_forbidden();
    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.delete(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_forbidden();
    let north = Warehouse::query()
        .filter(Warehouse::company_id.eq(s.alpha.id) & Warehouse::code.eq("NW"))
        .first_or_fail()
        .await?;
    app.post(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_forbidden();

    let shelf = reload_location(&shelf).await?;
    assert_eq!(shelf.name, "Shelf A");
    assert!(shelf.active);
    assert!(reload_warehouse(&north).await?.active);
    assert_eq!(reload_warehouse(&wh).await?.name, "Main warehouse");

    Ok(())
}

#[laravel::test]
async fn locations_edit_alone_renames_archives_and_restores_but_never_adds_or_deletes(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let user = member(&s.alpha, "e@t.test", &["inventory_user"], &[Permission::LocationsEdit]).await?;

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
        .json(json!({ "warehouse_id": wh.id, "name": "Shelf B" }))
        .await
        .assert_forbidden();
    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "South", "code": "SW" }))
        .await
        .assert_forbidden();
    app.delete(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert!(exists(&shelf).await?);

    app.put(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Dock" }))
        .await
        .assert_redirect();
    app.post(format!("/alpha/locations/{}/archive", shelf.id))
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
    app.delete(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    app.delete(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    app.put(format!("/alpha/warehouses/{}", north.id))
        .acting_as(&user)
        .json(json!({ "name": "North yard", "code": "NY" }))
        .await
        .assert_redirect();

    let shelf = reload_location(&shelf).await?;
    assert_eq!(shelf.display_name().await?, "NY/Dock");
    assert!(shelf.active);
    assert_eq!(
        Warehouse::query()
            .filter(Warehouse::company_id.eq(s.alpha.id))
            .count()
            .await?,
        2
    );

    Ok(())
}

#[laravel::test]
async fn locations_delete_alone_deletes_but_never_archives(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let fresh = location(&s.alpha, &wh, "Fresh").await?;
    let user = member(
        &s.alpha,
        "x@t.test",
        &["inventory_user"],
        &[Permission::LocationsDelete],
    )
    .await?;

    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.put(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "Renamed" }))
        .await
        .assert_forbidden();
    app.delete(format!("/alpha/locations/{}", fresh.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!exists(&fresh).await?);
    assert!(reload_location(&shelf).await?.active);

    Ok(())
}

#[laravel::test]
async fn without_locations_view_the_pages_and_menu_are_closed_but_writes_follow_their_own_permission(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    // Sales only: no locations permission at all.
    let sales = member(&s.alpha, "s@t.test", &["sales_manager"], &[]).await?;
    for url in [
        "/alpha/locations".to_owned(),
        "/alpha/locations/create".to_owned(),
        "/alpha/warehouses/create".to_owned(),
        format!("/alpha/locations/{}", shelf.id),
        format!("/alpha/warehouses/{}", wh.id),
    ] {
        app.get(&url).acting_as(&sales).await.assert_forbidden();
    }
    for (method, url) in [
        ("post", format!("/alpha/locations/{}/archive", shelf.id)),
        ("delete", format!("/alpha/locations/{}/archive", shelf.id)),
        ("delete", format!("/alpha/locations/{}", shelf.id)),
        ("post", format!("/alpha/warehouses/{}/archive", wh.id)),
        ("delete", format!("/alpha/warehouses/{}/archive", wh.id)),
    ] {
        let request = if method == "post" {
            app.post(&url)
        } else {
            app.delete(&url)
        };
        request.acting_as(&sales).json(json!({})).await.assert_forbidden();
    }
    app.put(format!("/alpha/warehouses/{}", wh.id))
        .acting_as(&sales)
        .json(json!({ "name": "Mine", "code": "WH" }))
        .await
        .assert_forbidden();
    assert!(exists(&shelf).await?);
    assert_eq!(reload_warehouse(&wh).await?.name, "Main warehouse");

    Ok(())
}

#[laravel::test]
async fn a_super_admin_manages_locations_without_any_group(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;
    let wh = main_warehouse(&s.alpha).await?;
    let fresh = location(&s.alpha, &wh, "Fresh").await?;

    for url in [
        "/alpha/locations".to_owned(),
        "/alpha/locations/create".to_owned(),
        "/alpha/warehouses/create".to_owned(),
        format!("/alpha/locations/{}", fresh.id),
        format!("/alpha/warehouses/{}", wh.id),
    ] {
        app.get(&url).acting_as(&admin).await.assert_ok();
    }
    app.post("/alpha/warehouses")
        .acting_as(&admin)
        .json(json!({ "name": "North", "code": "NW" }))
        .await
        .assert_redirect();
    app.post("/alpha/locations")
        .acting_as(&admin)
        .json(json!({ "warehouse_id": wh.id, "name": "Shelf B" }))
        .await
        .assert_redirect();
    app.post(format!("/alpha/locations/{}/archive", fresh.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect();
    app.delete(format!("/alpha/locations/{}", fresh.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!exists(&fresh).await?);

    Ok(())
}

// --- Isolation ----------------------------------------------------------------------------

#[laravel::test]
async fn no_write_route_reaches_betas_warehouses_or_locations(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let beta_wh = main_warehouse(&s.beta).await?;
    let beta_shelf = location(&s.beta, &beta_wh, "Beta shelf").await?;
    let beta_old = location(&s.beta, &beta_wh, "Beta old").await?;
    archive_location(&beta_old).await?;
    // Beta's North has only archived locations, so archiving it would succeed for Beta.
    let beta_north = warehouse(&s.beta, "Beta north", "BN").await?;
    let beta_north_old = location(&s.beta, &beta_north, "Old dock").await?;
    archive_location(&beta_north_old).await?;
    let beta_south = warehouse(&s.beta, "Beta south", "BS").await?;
    archive_warehouse(&beta_south).await?;
    let before = all_entries().await?;

    for prefix in ["/beta", "/alpha"] {
        for url in [
            format!("{prefix}/locations/{}", beta_shelf.id),
            format!("{prefix}/warehouses/{}", beta_wh.id),
        ] {
            assert_cannot_reach(&app, &user, &url).await;
        }
    }
    assert_cannot_reach(&app, &user, "/beta/locations/create").await;
    assert_cannot_reach(&app, &user, "/beta/warehouses/create").await;

    let mut statuses = Vec::new();
    for prefix in ["/beta", "/alpha"] {
        let writes = [
            (
                "put",
                format!("{prefix}/locations/{}", beta_shelf.id),
                json!({ "warehouse_id": beta_wh.id, "name": "Hacked" }),
            ),
            ("delete", format!("{prefix}/locations/{}", beta_shelf.id), json!({})),
            (
                "post",
                format!("{prefix}/locations/{}/archive", beta_shelf.id),
                json!({}),
            ),
            (
                "delete",
                format!("{prefix}/locations/{}/archive", beta_old.id),
                json!({}),
            ),
            (
                "put",
                format!("{prefix}/warehouses/{}", beta_wh.id),
                json!({ "name": "Hacked", "code": "HX" }),
            ),
            (
                "post",
                format!("{prefix}/warehouses/{}/archive", beta_north.id),
                json!({}),
            ),
            (
                "delete",
                format!("{prefix}/warehouses/{}/archive", beta_south.id),
                json!({}),
            ),
        ];
        for (method, url, body) in writes {
            let request = match method {
                "put" => app.put(&url),
                "post" => app.post(&url),
                _ => app.delete(&url),
            };
            let status = request.acting_as(&user).json(body).await.status().as_u16();
            statuses.push((method, url, status));
        }
    }
    for (method, body) in [
        (
            "/beta/locations",
            json!({ "warehouse_id": beta_wh.id, "name": "Planted" }),
        ),
        ("/beta/warehouses", json!({ "name": "Planted", "code": "PL" })),
    ] {
        let status = app.post(method).acting_as(&user).json(body).await.status().as_u16();
        statuses.push(("post", method.to_owned(), status));
    }
    for (method, url, status) in &statuses {
        assert!(is_refused(*status), "{method} {url}: expected 403 or 404, got {status}");
    }

    let shelf = reload_location(&beta_shelf).await?;
    assert_eq!(shelf.name, "Beta shelf");
    assert!(shelf.active);
    assert!(!reload_location(&beta_old).await?.active);
    assert_eq!(reload_warehouse(&beta_wh).await?.name, "Main warehouse");
    assert!(reload_warehouse(&beta_north).await?.active);
    assert!(!reload_warehouse(&beta_south).await?.active);
    assert!(!Location::query().filter(Location::name.eq("Planted")).exists().await?);
    assert!(!Warehouse::query().filter(Warehouse::code.eq("PL")).exists().await?);
    assert_eq!(all_entries().await?, before, "nothing was logged");

    Ok(())
}

#[laravel::test]
async fn the_create_page_never_preselects_another_companys_or_an_archived_warehouse(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let beta_wh = main_warehouse(&s.beta).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let south = warehouse(&s.alpha, "South", "SW").await?;
    archive_warehouse(&south).await?;

    for (id, expected) in [
        (beta_wh.id, Value::Null),
        (south.id, Value::Null),
        (north.id, json!(north.id)),
    ] {
        let response = app
            .get(format!("/alpha/locations/create?warehouse={id}"))
            .acting_as(&user)
            .await;
        response
            .assert_ok()
            .assert_inertia()
            .equals("warehouseId", expected)
            .has_count("warehouses", 2);
    }
    // A malformed id is just ignored.
    app.get("/alpha/locations/create?warehouse=abc")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("warehouseId", Value::Null);

    Ok(())
}

#[laravel::test]
async fn betas_audit_log_never_lists_alphas_warehouses_or_locations(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let alpha_manager = manager(&s.alpha, "m@t.test").await?;
    app.post("/alpha/warehouses")
        .acting_as(&alpha_manager)
        .json(json!({ "name": "Secret north", "code": "SN" }))
        .await
        .assert_redirect();
    let beta_admin = member(&s.beta, "b@t.test", &[access::ADMINISTRATOR], &[]).await?;

    let response = app.get("/beta/settings/audit?status=all").acting_as(&beta_admin).await;
    response
        .assert_ok()
        .assert_inertia()
        .satisfies("entries.data", |rows: Vec<Value>| {
            rows.iter().all(|row| row["recordLabel"] != "Secret north")
        });
    let logs = AuditLog::query()
        .filter(AuditLog::record_type.eq("warehouse") & AuditLog::record_label.eq("Secret north"))
        .get()
        .await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].company_id, Some(s.alpha.id));

    Ok(())
}

// --- Validation and odd input -------------------------------------------------------------

#[laravel::test]
async fn warehouse_codes_are_trimmed_uppercased_and_checked(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;

    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "  North  ", "code": " nw2 " }))
        .await
        .assert_redirect();
    let north = Warehouse::query()
        .filter(Warehouse::company_id.eq(s.alpha.id) & Warehouse::code.eq("NW2"))
        .first_or_fail()
        .await?;
    assert_eq!(north.name, "North");

    // Lowercase clashes with the stored uppercase code.
    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "Other", "code": "wh" }))
        .await
        .assert_invalid(&["code"]);
    for bad in [
        json!("123456789"),
        json!("é"),
        json!("N_W"),
        json!("   "),
        json!(null),
        json!(12),
    ] {
        let status = app
            .post("/alpha/warehouses")
            .acting_as(&user)
            .json(json!({ "name": "Other", "code": bad }))
            .await
            .status()
            .as_u16();
        assert_eq!(status, 422, "code {bad}");
    }
    for bad in [json!(""), json!("   "), json!("x".repeat(101)), json!(null)] {
        app.post("/alpha/warehouses")
            .acting_as(&user)
            .json(json!({ "name": bad, "code": "OK" }))
            .await
            .assert_invalid(&["name"]);
    }
    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "ü".repeat(100), "code": "LONG1234" }))
        .await
        .assert_redirect();
    assert_eq!(
        Warehouse::query()
            .filter(Warehouse::company_id.eq(s.alpha.id))
            .count()
            .await?,
        3
    );

    Ok(())
}

#[laravel::test]
async fn location_names_are_trimmed_and_unique_ignoring_case(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let before = all_entries().await?;

    for name in [
        json!("  shelf a  "),
        json!("STOCK"),
        json!(""),
        json!("   "),
        json!("x".repeat(101)),
        json!(null),
    ] {
        app.post("/alpha/locations")
            .acting_as(&user)
            .json(json!({ "warehouse_id": wh.id, "name": name }))
            .await
            .assert_invalid(&["name"]);
    }
    assert_eq!(all_entries().await?, before, "a refused save logs nothing");

    // Changing only the case of its own name is fine.
    app.put(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "SHELF A" }))
        .await
        .assert_redirect();
    assert_eq!(reload_location(&shelf).await?.name, "SHELF A");

    app.post("/alpha/locations")
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "  Shelf B  " }))
        .await
        .assert_redirect();
    assert!(
        Location::query()
            .filter(Location::warehouse_id.eq(wh.id) & Location::name.eq("Shelf B"))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn odd_warehouse_ids_are_refused_as_input(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;

    for bad in [
        json!("abc"),
        json!(-1),
        json!(0),
        json!(1.5),
        json!(null),
        json!([wh.id]),
        json!("99999999999999999999"),
    ] {
        let status = app
            .post("/alpha/locations")
            .acting_as(&user)
            .json(json!({ "warehouse_id": bad, "name": "Odd" }))
            .await
            .status()
            .as_u16();
        assert_eq!(status, 422, "create with warehouse_id {bad}");
        let status = app
            .put(format!("/alpha/locations/{}", shelf.id))
            .acting_as(&user)
            .json(json!({ "warehouse_id": bad, "name": "Odd" }))
            .await
            .status()
            .as_u16();
        assert_eq!(status, 422, "update with warehouse_id {bad}");
    }
    app.post("/alpha/locations")
        .acting_as(&user)
        .json(json!({ "name": "Odd" }))
        .await
        .assert_invalid(&["warehouse_id"]);
    assert!(!Location::query().filter(Location::name.eq("Odd")).exists().await?);
    assert_eq!(reload_location(&shelf).await?.name, "Shelf A");

    // A location id that doesn't exist.
    for url in [
        "/alpha/locations/999999",
        "/alpha/locations/abc",
        "/alpha/warehouses/999999",
    ] {
        assert_cannot_reach(&app, &user, url).await;
    }

    Ok(())
}

#[laravel::test]
async fn forged_fields_never_change_main_active_or_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;

    app.put(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({
            "warehouse_id": wh.id, "name": "Shelf Z",
            "is_main": true, "active": false, "company_id": s.beta.id, "id": 1,
        }))
        .await
        .assert_redirect();
    let shelf = reload_location(&shelf).await?;
    assert_eq!(shelf.name, "Shelf Z");
    assert!(!shelf.is_main);
    assert!(shelf.active);
    assert_eq!(shelf.company_id, s.alpha.id);

    app.post("/alpha/locations")
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "Forged", "is_main": true, "active": false, "company_id": s.beta.id }))
        .await
        .assert_redirect();
    let forged = Location::query()
        .filter(Location::name.eq("Forged"))
        .first_or_fail()
        .await?;
    assert!(!forged.is_main);
    assert!(forged.active);
    assert_eq!(forged.company_id, s.alpha.id);

    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "Forged", "code": "FG", "active": false, "company_id": s.beta.id }))
        .await
        .assert_redirect();
    let forged = Warehouse::query()
        .filter(Warehouse::code.eq("FG"))
        .first_or_fail()
        .await?;
    assert!(forged.active);
    assert_eq!(forged.company_id, s.alpha.id);

    Ok(())
}

// --- The main location --------------------------------------------------------------------

#[laravel::test]
async fn the_main_location_can_be_renamed_but_never_moved_archived_or_deleted(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let stock = main_location(&s.alpha).await?;
    let before = entries("location", stock.id).await?.len();

    app.put(format!("/alpha/locations/{}", stock.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Stock" }))
        .await
        .assert_invalid(&["warehouse_id"]);
    app.post(format!("/alpha/locations/{}/archive", stock.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["location"]);
    app.delete(format!("/alpha/locations/{}", stock.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["location"]);
    assert_eq!(
        entries("location", stock.id).await?.len(),
        before,
        "refusals log nothing"
    );

    app.put(format!("/alpha/locations/{}", stock.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "Main stock" }))
        .await
        .assert_redirect();
    let stock = reload_location(&stock).await?;
    assert_eq!(stock.name, "Main stock");
    assert!(stock.is_main);
    assert!(stock.active);
    assert_eq!(stock.warehouse_id, wh.id);
    app.post(format!("/alpha/locations/{}/archive", stock.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["location"]);

    // Its page says why, and the main warehouse's page too.
    app.get(format!("/alpha/locations/{}", stock.id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .satisfies("location.archiveBlocker", |reason: String| {
            reason.contains("main location")
        });
    app.get(format!("/alpha/warehouses/{}", wh.id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("warehouse.isMain", true)
        .satisfies("warehouse.archiveBlocker", |reason: String| {
            reason.contains("main location")
        });

    Ok(())
}

// --- Archiving ----------------------------------------------------------------------------

#[laravel::test]
async fn archiving_twice_or_restoring_an_active_location_logs_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;

    app.delete(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    app.delete(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(entries("location", shelf.id).await?.len(), 1);
    assert_eq!(entries("warehouse", north.id).await?.len(), 1);

    for _ in 0..2 {
        app.post(format!("/alpha/locations/{}/archive", shelf.id))
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_redirect();
    }
    let events: Vec<String> = entries("location", shelf.id)
        .await?
        .into_iter()
        .map(|e| e.event)
        .collect();
    assert_eq!(events, ["created", "location.archived"]);
    let archived = entries("location", shelf.id).await?.pop().unwrap();
    assert_eq!(archived.record_label, "WH/Shelf A");

    Ok(())
}

#[laravel::test]
async fn an_empty_warehouse_archives_and_a_restored_one_keeps_its_locations_archived(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let empty = warehouse(&s.alpha, "Empty", "EM").await?;
    app.post(format!("/alpha/warehouses/{}/archive", empty.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!reload_warehouse(&empty).await?.active);

    let north = warehouse(&s.alpha, "North", "NW").await?;
    let dock = location(&s.alpha, &north, "Dock").await?;
    let gate = location(&s.alpha, &north, "Gate").await?;
    let yard = location(&s.alpha, &north, "Yard").await?;
    archive_location(&dock).await?;
    app.get(format!("/alpha/warehouses/{}", north.id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("warehouse.archiveBlocker", "Archive its 2 active locations first.");
    archive_location(&gate).await?;
    app.post(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid_messages(&[("warehouse", "last active location")]);
    archive_location(&yard).await?;
    app.post(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    app.delete(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();

    assert!(reload_warehouse(&north).await?.active);
    for location in [&dock, &gate, &yard] {
        assert!(
            !reload_location(location).await?.active,
            "{} stays archived",
            location.name
        );
    }
    // Then each comes back one by one.
    app.delete(format!("/alpha/locations/{}/archive", dock.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(reload_location(&dock).await?.active);

    Ok(())
}

#[laravel::test]
async fn nothing_is_added_moved_or_restored_into_an_archived_warehouse(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let dock = location(&s.alpha, &north, "Dock").await?;
    archive_location(&dock).await?;
    archive_warehouse(&north).await?;
    let fresh = location(&s.alpha, &wh, "Fresh").await?;
    let before = all_entries().await?;

    app.post("/alpha/locations")
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Late" }))
        .await
        .assert_invalid(&["warehouse_id"]);
    app.put(format!("/alpha/locations/{}", fresh.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Fresh" }))
        .await
        .assert_invalid(&["warehouse_id"]);
    app.delete(format!("/alpha/locations/{}/archive", dock.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid_messages(&[("location", "Restore the warehouse first")]);

    assert_eq!(reload_location(&fresh).await?.warehouse_id, wh.id);
    assert!(!reload_location(&dock).await?.active);
    assert_eq!(all_entries().await?, before, "refusals log nothing");

    // The create page offers only active warehouses.
    app.get("/alpha/locations/create")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("warehouses", 1)
        .equals("warehouses.0.code", "WH");

    Ok(())
}

#[laravel::test]
async fn an_archived_location_takes_no_stock_until_restored(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(receive(&s.alpha, &bolt, &shelf, "1", "1.00").await.is_err());

    app.delete(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    receive(&s.alpha, &bolt, &shelf, "1", "1.00").await?;

    Ok(())
}

#[laravel::test]
async fn a_location_holding_only_reserved_or_a_fraction_cannot_be_archived(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    receive(&s.alpha, &bolt, &shelf, "0.001", "1.00").await?;
    let before = all_entries().await?;

    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid_messages(&[("location", "holds or reserves stock")]);
    assert!(reload_location(&shelf).await?.active);
    assert_eq!(all_entries().await?, before);

    app.get(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("location.used", true)
        .equals("location.productCount", 1)
        .satisfies("location.archiveBlocker", |reason: String| reason.contains("stock"));

    Ok(())
}

// --- Deleting -----------------------------------------------------------------------------

/// A move written straight to the table, pointing at `from` and/or `to` only (no level rows).
async fn bare_move(company: &Company, product_id: i64, from: Option<i64>, to: Option<i64>) -> laravel::Result<()> {
    let company_id = company.id;
    db::query!(
        "INSERT INTO stock_moves (company_id, product_id, kind, from_location_id, to_location_id, quantity, \
         unit_cost, average_cost_after, quantity_after, created_at) \
         VALUES ({company_id}, {product_id}, 'adjustment', {from}, {to}, 1, 0, 0, 0, now())"
    )
    .statement()
    .await?;
    Ok(())
}

#[laravel::test]
async fn a_location_at_either_end_of_a_move_cannot_be_deleted(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let source = location(&s.alpha, &wh, "Source").await?;
    let target = location(&s.alpha, &wh, "Target").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    bare_move(&s.alpha, bolt.id, Some(source.id), None).await?;
    bare_move(&s.alpha, bolt.id, None, Some(target.id)).await?;
    assert!(!StockLevel::query().exists().await?, "no level points at either");
    let before = all_entries().await?;

    for location in [&source, &target] {
        app.delete(format!("/alpha/locations/{}", location.id))
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_invalid(&["location"]);
        assert!(exists(location).await?);
        // Nor moved to another warehouse.
        let north = Warehouse::query()
            .filter(Warehouse::company_id.eq(s.alpha.id) & Warehouse::code.eq("NW"))
            .first()
            .await?;
        let north = match north {
            Some(north) => north,
            None => warehouse(&s.alpha, "North", "NW").await?,
        };
        app.put(format!("/alpha/locations/{}", location.id))
            .acting_as(&user)
            .json(json!({ "warehouse_id": north.id, "name": location.name }))
            .await
            .assert_invalid(&["warehouse_id"]);
        assert_eq!(reload_location(location).await?.warehouse_id, wh.id);
    }
    // Only the North warehouse's own created entry was added.
    assert_eq!(all_entries().await?, before + 1);

    Ok(())
}

#[laravel::test]
async fn an_emptied_location_can_be_renamed_and_archived_but_not_moved_or_deleted(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let stock_location = main_location(&s.alpha).await?;
    receive(&s.alpha, &bolt, &shelf, "2", "1.00").await?;
    stock::apply(
        &s.alpha,
        vec![NewMove::transfer(bolt.id, shelf.id, stock_location.id, d("2"))],
    )
    .await?;

    app.put(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Shelf A" }))
        .await
        .assert_invalid_messages(&[("warehouse_id", "stays in its warehouse")]);
    app.delete(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid_messages(&[("location", "Archive it instead")]);
    app.put(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": "Shelf Z" }))
        .await
        .assert_redirect();
    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();

    let shelf = reload_location(&shelf).await?;
    assert_eq!(shelf.name, "Shelf Z");
    assert_eq!(shelf.warehouse_id, wh.id);
    assert!(!shelf.active);
    let events: Vec<String> = entries("location", shelf.id)
        .await?
        .into_iter()
        .map(|e| e.event)
        .collect();
    assert_eq!(events, ["created", "updated", "location.archived"]);

    Ok(())
}

#[laravel::test]
async fn an_archived_unused_location_can_be_deleted_and_the_entry_keeps_its_name(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let dock = location(&s.alpha, &north, "Dock").await?;
    archive_location(&dock).await?;

    app.delete(format!("/alpha/locations/{}", dock.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect_to("/alpha/locations");
    assert!(!exists(&dock).await?);
    let deleted = entries("location", dock.id).await?.pop().unwrap();
    assert_eq!(deleted.event, "deleted");
    assert_eq!(deleted.record_label, "NW/Dock");
    assert_eq!(deleted.company_id, Some(s.alpha.id));
    assert_cannot_reach(&app, &user, &format!("/alpha/locations/{}", dock.id)).await;

    Ok(())
}

// --- History ------------------------------------------------------------------------------

#[laravel::test]
async fn saves_that_change_nothing_log_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let before = all_entries().await?;

    app.put(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .json(json!({ "warehouse_id": wh.id, "name": " Shelf A " }))
        .await
        .assert_redirect();
    app.put(format!("/alpha/warehouses/{}", wh.id))
        .acting_as(&user)
        .json(json!({ "name": "Main warehouse", "code": "wh" }))
        .await
        .assert_redirect();
    assert_eq!(all_entries().await?, before);

    Ok(())
}

#[laravel::test]
async fn a_code_change_shows_in_every_full_name_and_new_entries(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;

    app.put(format!("/alpha/warehouses/{}", wh.id))
        .acting_as(&user)
        .json(json!({ "name": "Main warehouse", "code": "cw" }))
        .await
        .assert_redirect();
    let logged = entries("warehouse", wh.id).await?.pop().unwrap();
    assert_eq!(logged.event, "updated");
    assert_eq!(logged.changes.0.len(), 1, "only the code changed");
    assert_eq!(logged.changes.0[0].field, "Code");
    assert_eq!(logged.changes.0[0].new.as_deref(), Some("CW"));

    app.get("/alpha/locations")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("locations.data.0.fullName", "CW/Stock")
        .equals("locations.data.1.fullName", "CW/Shelf A")
        .equals("groups.0.label", "Main warehouse (CW)");
    app.get(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("location.fullName", "CW/Shelf A");
    app.get(format!("/alpha/warehouses/{}", wh.id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("locations.1.fullName", "CW/Shelf A");

    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    let archived = entries("location", shelf.id).await?.pop().unwrap();
    assert_eq!(archived.record_label, "CW/Shelf A");

    let history = page_history(&app, &user, format!("/alpha/warehouses/{}", wh.id)).await;
    assert!(
        history.iter().any(|entry| entry.to_string().contains("CW")),
        "the warehouse page's History shows the code change: {history:?}"
    );

    Ok(())
}

#[laravel::test]
async fn each_action_writes_one_entry_by_the_user(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;

    app.post("/alpha/warehouses")
        .acting_as(&user)
        .json(json!({ "name": "North", "code": "NW" }))
        .await
        .assert_redirect();
    let north = Warehouse::query()
        .filter(Warehouse::company_id.eq(s.alpha.id) & Warehouse::code.eq("NW"))
        .first_or_fail()
        .await?;
    app.post("/alpha/locations")
        .acting_as(&user)
        .json(json!({ "warehouse_id": north.id, "name": "Dock" }))
        .await
        .assert_redirect();
    let dock = Location::query()
        .filter(Location::warehouse_id.eq(north.id) & Location::name.eq("Dock"))
        .first_or_fail()
        .await?;
    // A new warehouse comes with its own Stock location: archived here, so the warehouse can be.
    let stock = Location::query()
        .filter(Location::warehouse_id.eq(north.id) & Location::name.eq("Stock"))
        .first_or_fail()
        .await?;
    archive_location(&stock).await?;
    let start = all_entries().await?;
    for (method, url) in [
        ("post", format!("/alpha/locations/{}/archive", dock.id)),
        ("post", format!("/alpha/warehouses/{}/archive", north.id)),
        ("delete", format!("/alpha/warehouses/{}/archive", north.id)),
        ("delete", format!("/alpha/locations/{}/archive", dock.id)),
        ("delete", format!("/alpha/locations/{}", dock.id)),
    ] {
        let before = all_entries().await?;
        let request = if method == "post" {
            app.post(&url)
        } else {
            app.delete(&url)
        };
        request.acting_as(&user).json(json!({})).await.assert_redirect();
        assert_eq!(all_entries().await?, before + 1, "{method} {url} writes one entry");
    }
    assert_eq!(all_entries().await?, start + 5);

    let logs: Vec<AuditLog> = AuditLog::query()
        .filter(
            (AuditLog::record_type.eq("location") & AuditLog::record_id.eq(dock.id))
                | (AuditLog::record_type.eq("warehouse") & AuditLog::record_id.eq(north.id)),
        )
        .order_by(AuditLog::id)
        .get()
        .await?;
    let events: Vec<&str> = logs.iter().map(|log| log.event.as_str()).collect();
    assert_eq!(
        events,
        [
            "created",
            "created",
            "location.archived",
            "warehouse.archived",
            "warehouse.restored",
            "location.restored",
            "deleted"
        ]
    );
    assert!(logs.iter().all(|log| log.user_id == Some(user.id)));
    assert!(logs.iter().all(|log| log.company_id == Some(s.alpha.id)));
    let created = &logs[0];
    assert!(
        created
            .changes
            .0
            .iter()
            .any(|c| c.field == "Code" && c.new.as_deref() == Some("NW")),
        "{:?}",
        created.changes.0
    );

    Ok(())
}

// --- The list -----------------------------------------------------------------------------

#[laravel::test]
async fn the_list_pages_keep_group_headers_and_their_full_counts(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let north = warehouse(&s.alpha, "North", "NW").await?;
    for n in 1..=30 {
        location(&s.alpha, &wh, &format!("Bin {n:02}")).await?;
        location(&s.alpha, &north, &format!("Bin {n:02}")).await?;
    }

    let response = app.get("/alpha/locations?per_page=25").acting_as(&user).await;
    response
        .assert_inertia()
        .equals("locations.total", 61)
        .has_count("locations.data", 25)
        .equals("locations.data.0.fullName", "WH/Stock")
        .equals("locations.data.24.fullName", "WH/Bin 24")
        .has_count("groups", 1)
        .equals("groups.0.count", 31)
        .satisfies("locations.next_page_url", |url: String| {
            url.contains("/alpha/locations") && url.contains("per_page=25") && url.contains("page=2")
        });
    let response = app.get("/alpha/locations?per_page=25&page=2").acting_as(&user).await;
    response
        .assert_inertia()
        .has_count("locations.data", 25)
        .equals("locations.data.0.fullName", "WH/Bin 25")
        .equals("locations.data.6.fullName", "NW/Bin 01")
        .has_count("groups", 2)
        .equals("groups.0.label", "Main warehouse (WH)")
        .equals("groups.0.count", 31)
        .equals("groups.1.label", "North (NW)")
        .equals("groups.1.count", 30);
    let response = app.get("/alpha/locations?per_page=25&page=3").acting_as(&user).await;
    response
        .assert_inertia()
        .has_count("locations.data", 11)
        .equals("locations.data.10.fullName", "NW/Bin 30");

    // Counts follow the search, across pages.
    let response = app
        .get(format!("/alpha/locations?search=bin%200&warehouse={}", north.id))
        .acting_as(&user)
        .await;
    response
        .assert_inertia()
        .has_count("locations.data", 9)
        .has_count("groups", 1)
        .equals("groups.0.count", 9);

    Ok(())
}

#[laravel::test]
async fn products_in_stock_count_only_products_on_hand(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let stock_location = main_location(&s.alpha).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    receive(&s.alpha, &bolt, &shelf, "5", "1.00").await?;
    receive(&s.alpha, &nut, &shelf, "5", "1.00").await?;
    stock::apply(
        &s.alpha,
        vec![NewMove::transfer(nut.id, shelf.id, stock_location.id, d("5"))],
    )
    .await?;
    // Beta's stock of the same product never counts in Alpha.
    let beta_stock = main_location(&s.beta).await?;
    receive(&s.beta, &bolt, &beta_stock, "7", "1.00").await?;

    app.get("/alpha/locations")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("locations.data.0.fullName", "WH/Stock")
        .equals("locations.data.0.productCount", 1)
        .equals("locations.data.1.fullName", "WH/Shelf A")
        .equals("locations.data.1.productCount", 1);

    Ok(())
}

#[laravel::test]
async fn odd_list_filters_never_fail(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = manager(&s.alpha, "m@t.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    location(&s.alpha, &wh, "100% Cotton_bin").await?;

    for (query, rows) in [
        ("search=%25", 1),
        ("search=_", 1),
        ("search=%5C", 0),
        ("search=nothing", 0),
        ("status=bogus", 2),
        ("warehouse=abc", 2),
        ("warehouse=-1", 0),
        ("per_page=7", 2),
        ("page=999", 0),
        ("page=-1", 2),
    ] {
        let response = app.get(format!("/alpha/locations?{query}")).acting_as(&user).await;
        response.assert_ok().assert_inertia().has_count("locations.data", rows);
    }

    Ok(())
}
