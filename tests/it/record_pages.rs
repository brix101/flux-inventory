//! The server side the one-part record pages (Categories, Units, Locations, Warehouses, Groups)
//! rely on since Sprint 30 slice 4: Create opens the saved record (the page is keyed by id), Save
//! comes back to the record page, a refused Save changes and logs nothing (the card stays marked),
//! a Save with nothing changed logs nothing, and the props the "⋯" menu reads.

use crate::support::{
    entries, group, location, main_location, main_warehouse, manager_of, product, receive, two_companies,
};
use app::models::{Category, Group, Location, Unit, UnitCategory, Warehouse};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn category(name: &str) -> laravel::Result<Category> {
    create!(Category::factory() { name: name, parent_id: None::<i64> }).await
}

async fn unit(name: &str) -> laravel::Result<Unit> {
    create!(Unit::factory() {
        name: name,
        unit_category_id: UnitCategory::WEIGHT,
        factor: "0.001".parse::<laravel::numeric::Decimal>().unwrap(),
    })
    .await
}

async fn warehouse(company: &app::models::Company, name: &str, code: &str) -> laravel::Result<Warehouse> {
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

async fn custom_group(app: &Application, user: &app::models::User, name: &str) -> laravel::Result<Group> {
    app.post("/alpha/settings/groups")
        .acting_as(user)
        .json(json!({ "name": name, "app": null, "permissions": ["locations:view"], "implies": [] }))
        .await
        .assert_redirect();
    Group::query().filter(Group::name.eq(name)).first_or_fail().await
}

#[laravel::test]
async fn create_opens_the_saved_record_on_every_one_part_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager_of(&s.alpha, "Ivy Manager", "ivy@manager.test").await?;
    let wh = main_warehouse(&s.alpha).await?;

    app.post("/alpha/categories")
        .acting_as(&admin)
        .json(json!({ "name": "Hardware", "parent_id": null }))
        .await
        .assert_redirect_to(format!(
            "/alpha/categories/{}",
            Category::query()
                .filter(Category::name.eq("Hardware"))
                .first_or_fail()
                .await?
                .id
        ));

    let response = app
        .post("/alpha/units")
        .acting_as(&admin)
        .json(json!({ "name": "Testgram", "unit_category_id": UnitCategory::WEIGHT, "factor": "0.001" }))
        .await;
    let testgram = Unit::query().filter(Unit::name.eq("Testgram")).first_or_fail().await?;
    response.assert_redirect_to(format!("/alpha/units/{}", testgram.id));

    let response = app
        .post("/alpha/locations")
        .acting_as(&admin)
        .json(json!({ "name": "Shelf A", "warehouse_id": wh.id }))
        .await;
    let shelf = Location::query()
        .filter(Location::name.eq("Shelf A"))
        .first_or_fail()
        .await?;
    response.assert_redirect_to(format!("/alpha/locations/{}", shelf.id));

    let response = app
        .post("/alpha/warehouses")
        .acting_as(&admin)
        .json(json!({ "name": "North", "code": "NW" }))
        .await;
    let north = Warehouse::query()
        .filter(Warehouse::code.eq("NW"))
        .first_or_fail()
        .await?;
    response.assert_redirect_to(format!("/alpha/warehouses/{}", north.id));

    let response = app
        .post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(json!({ "name": "Auditor", "app": null, "permissions": [], "implies": [] }))
        .await;
    let auditor = Group::query().filter(Group::name.eq("Auditor")).first_or_fail().await?;
    response.assert_redirect_to(format!("/alpha/settings/groups/{}", auditor.id));

    Ok(())
}

#[laravel::test]
async fn save_comes_back_to_the_record_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager_of(&s.alpha, "Ivy Manager", "ivy@manager.test").await?;
    let hardware = category("Hardware").await?;
    let testgram = unit("Testgram").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let auditor = custom_group(&app, &admin, "Auditor").await?;

    let cases: Vec<(String, Value)> = vec![
        (
            format!("/alpha/categories/{}", hardware.id),
            json!({ "name": "Tools", "parent_id": null }),
        ),
        (
            format!("/alpha/units/{}", testgram.id),
            json!({ "name": "Tiny gram", "unit_category_id": UnitCategory::WEIGHT, "factor": "0.001" }),
        ),
        (
            format!("/alpha/locations/{}", shelf.id),
            json!({ "name": "Shelf B", "warehouse_id": wh.id }),
        ),
        (
            format!("/alpha/warehouses/{}", wh.id),
            json!({ "name": "Central", "code": "WH" }),
        ),
        (
            format!("/alpha/settings/groups/{}", auditor.id),
            json!({ "name": "Auditors", "app": null, "permissions": ["locations:view"], "implies": [] }),
        ),
    ];
    for (url, body) in cases {
        app.put(&url)
            .acting_as(&admin)
            .from(&url)
            .json(body)
            .await
            .assert_redirect_to(&url);
    }

    assert_eq!(Category::find_or_fail(hardware.id).await?.name, "Tools");
    assert_eq!(Unit::find_or_fail(testgram.id).await?.name, "Tiny gram");
    assert_eq!(Location::find_or_fail(shelf.id).await?.name, "Shelf B");
    assert_eq!(Warehouse::find_or_fail(wh.id).await?.name, "Central");
    assert_eq!(Group::find_or_fail(auditor.id).await?.name, "Auditors");

    Ok(())
}

#[laravel::test]
async fn a_refused_save_changes_and_logs_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager_of(&s.alpha, "Ivy Manager", "ivy@manager.test").await?;
    let hardware = category("Hardware").await?;
    let testgram = unit("Testgram").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let shelf = location(&s.alpha, &wh, "Shelf A").await?;
    let auditor = custom_group(&app, &admin, "Auditor").await?;

    let cases: Vec<(&str, i64, String, Value, &str)> = vec![
        (
            "category",
            hardware.id,
            format!("/alpha/categories/{}", hardware.id),
            json!({ "name": "  ", "parent_id": null }),
            "name",
        ),
        (
            "unit",
            testgram.id,
            format!("/alpha/units/{}", testgram.id),
            json!({ "name": "Tiny", "unit_category_id": UnitCategory::WEIGHT, "factor": "-1" }),
            "factor",
        ),
        (
            "location",
            shelf.id,
            format!("/alpha/locations/{}", shelf.id),
            json!({ "name": "", "warehouse_id": wh.id }),
            "name",
        ),
        (
            "warehouse",
            wh.id,
            format!("/alpha/warehouses/{}", wh.id),
            json!({ "name": "Central", "code": "no good!" }),
            "code",
        ),
        (
            "group",
            auditor.id,
            format!("/alpha/settings/groups/{}", auditor.id),
            json!({ "name": "", "app": null, "permissions": [], "implies": [] }),
            "name",
        ),
    ];
    for (record_type, id, url, body, field) in cases {
        let before = entries(record_type, id).await?.len();
        app.put(&url)
            .acting_as(&admin)
            .from(&url)
            .json(body)
            .await
            .assert_invalid(&[field]);
        assert_eq!(
            entries(record_type, id).await?.len(),
            before,
            "{record_type} logged a refused save"
        );
    }

    assert_eq!(Category::find_or_fail(hardware.id).await?.name, "Hardware");
    assert_eq!(Unit::find_or_fail(testgram.id).await?.name, "Testgram");
    assert_eq!(Location::find_or_fail(shelf.id).await?.name, "Shelf A");
    assert_eq!(Warehouse::find_or_fail(wh.id).await?.name, wh.name);
    let auditor = Group::find_or_fail(auditor.id).await?;
    assert_eq!(auditor.name, "Auditor");
    assert_eq!(
        auditor
            .permissions()
            .pluck(app::models::GroupPermission::permission)
            .await?,
        vec!["locations:view".to_string()],
        "a refused group save keeps its permissions"
    );

    Ok(())
}

#[laravel::test]
async fn a_save_with_nothing_changed_logs_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager_of(&s.alpha, "Ivy Manager", "ivy@manager.test").await?;
    let hardware = category("Hardware").await?;
    let testgram = unit("Testgram").await?;
    let inventory_user = group(&s.alpha, "inventory_user").await?;
    app.post("/alpha/settings/groups")
        .acting_as(&admin)
        .json(json!({
            "name": "Auditor",
            "app": null,
            "permissions": ["locations:view", "audit:view"],
            "implies": [inventory_user.id],
        }))
        .await
        .assert_redirect();
    let auditor = Group::query().filter(Group::name.eq("Auditor")).first_or_fail().await?;

    let cases: Vec<(&str, i64, String, Value)> = vec![
        (
            "category",
            hardware.id,
            format!("/alpha/categories/{}", hardware.id),
            json!({ "name": "Hardware", "parent_id": null }),
        ),
        (
            "unit",
            testgram.id,
            format!("/alpha/units/{}", testgram.id),
            json!({ "name": "Testgram", "unit_category_id": UnitCategory::WEIGHT, "factor": "0.001" }),
        ),
        // The page keeps its lists sorted; the server must not care about the order either.
        (
            "group",
            auditor.id,
            format!("/alpha/settings/groups/{}", auditor.id),
            json!({
                "name": "Auditor",
                "app": null,
                "level": 0,
                "permissions": ["audit:view", "locations:view"],
                "implies": [inventory_user.id],
            }),
        ),
    ];
    for (record_type, id, url, body) in cases {
        let before = entries(record_type, id).await?.len();
        app.put(&url)
            .acting_as(&admin)
            .from(&url)
            .json(body)
            .await
            .assert_redirect_to(&url);
        assert_eq!(
            entries(record_type, id).await?.len(),
            before,
            "{record_type} logged a save that changed nothing"
        );
    }

    Ok(())
}

#[laravel::test]
async fn the_record_menu_gets_what_it_needs_to_offer_or_explain_each_action(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager_of(&s.alpha, "Ivy Manager", "ivy@manager.test").await?;
    let wh = main_warehouse(&s.alpha).await?;
    let stock = main_location(&s.alpha).await?;
    let used = location(&s.alpha, &wh, "Used shelf").await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;
    receive(&s.alpha, &bolt, &used, "1", "1").await?;

    // Locations: Delete only for a never-used, non-main one; Archive explains a location with stock.
    let response = app.get(format!("/alpha/locations/{}", used.id)).acting_as(&admin).await;
    response
        .assert_ok()
        .assert_inertia()
        .equals("location.used", true)
        .equals("location.isMain", false)
        .equals("location.warehouseActive", true)
        .has("location.archiveBlocker");
    let response = app
        .get(format!("/alpha/locations/{}", stock.id))
        .acting_as(&admin)
        .await;
    response.assert_ok().assert_inertia().equals("location.isMain", true);

    // Restore is off while the location's warehouse is archived.
    let north = warehouse(&s.alpha, "North", "NW").await?;
    let shelf = location(&s.alpha, &north, "Shelf A").await?;
    app.post(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect();
    // A warehouse with an active location explains why it can't be archived yet; once empty it can.
    let fresh = location(&s.alpha, &north, "Shelf B").await?;
    let response = app
        .get(format!("/alpha/warehouses/{}", north.id))
        .acting_as(&admin)
        .await;
    response
        .assert_ok()
        .assert_inertia()
        .equals("warehouse.active", true)
        .has("warehouse.archiveBlocker");
    app.delete(format!("/alpha/locations/{}", fresh.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect_to("/alpha/locations");
    app.post(format!("/alpha/warehouses/{}/archive", north.id))
        .acting_as(&admin)
        .from(&format!("/alpha/warehouses/{}", north.id))
        .json(json!({}))
        .await
        .assert_redirect_to(format!("/alpha/warehouses/{}", north.id));
    let response = app
        .get(format!("/alpha/warehouses/{}", north.id))
        .acting_as(&admin)
        .await;
    response
        .assert_ok()
        .assert_inertia()
        .equals("warehouse.active", false)
        .equals("warehouse.archiveBlocker", Value::Null);
    let response = app
        .get(format!("/alpha/locations/{}", shelf.id))
        .acting_as(&admin)
        .await;
    response
        .assert_ok()
        .assert_inertia()
        .equals("location.active", false)
        .equals("location.warehouseActive", false);
    // And the server refuses the restore the menu disables.
    app.delete(format!("/alpha/locations/{}/archive", shelf.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_invalid(&["location"]);

    // Groups: Delete isn't offered on a default group.
    let inventory_user = group(&s.alpha, "inventory_user").await?;
    let response = app
        .get(format!("/alpha/settings/groups/{}", inventory_user.id))
        .acting_as(&admin)
        .await;
    response
        .assert_ok()
        .assert_inertia()
        .equals("group.isDefault", true)
        .has("groupPermissions")
        .has("implies");
    let auditor = custom_group(&app, &admin, "Auditor").await?;
    let response = app
        .get(format!("/alpha/settings/groups/{}", auditor.id))
        .acting_as(&admin)
        .await;
    response
        .assert_ok()
        .assert_inertia()
        .equals("group.isDefault", false)
        .equals("groupPermissions", json!(["locations:view"]));

    Ok(())
}
