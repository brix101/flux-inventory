use crate::support;

use crate::support::{join, put_in_groups, two_companies};
use app::models::{AuditLog, Category, Product, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn category(name: &str, parent: Option<&Category>) -> laravel::Result<Category> {
    create!(Category::factory() {
        name: name,
        parent_id: parent.map(|p| p.id),
    })
    .await
}

async fn reload(category: &Category) -> laravel::Result<Category> {
    Category::query()
        .filter(Category::id.eq(category.id))
        .first_or_fail()
        .await
}

async fn category_logs(category: &Category) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::record_type.eq("category") & AuditLog::record_id.eq(category.id))
        .order_by(AuditLog::id)
        .get()
        .await
}

/// An Alpha member in the Inventory Manager group: every `categories:*` permission.
async fn manager(company: &app::models::Company) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Ivy Manager", email: "ivy@manager.test" }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, &["inventory_manager"]).await?;
    Ok(user)
}

// --- List and record page -----------------------------------------------------------------

#[laravel::test]
async fn the_list_shows_paths_in_tree_order(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    category("Paint", None).await?;
    let hardware = category("Hardware", None).await?;
    let fasteners = category("Fasteners", Some(&hardware)).await?;
    create!(Product::factory() { category_id: Some(fasteners.id) }).await?;

    app.get("/alpha/categories")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("categories/Index")
        .has_count("categories.data", 3)
        .equals("categories.data.0.path", "Hardware")
        .equals("categories.data.0.childCount", 1)
        .equals("categories.data.1.path", "Hardware / Fasteners")
        .equals("categories.data.1.productCount", 1)
        .equals("categories.data.2.path", "Paint");

    Ok(())
}

#[laravel::test]
async fn the_search_matches_the_whole_path(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    let hardware = category("Hardware", None).await?;
    category("Fasteners", Some(&hardware)).await?;
    category("Paint", None).await?;

    app.get("/alpha/categories?search=HARDWARE")
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .has_count("categories.data", 2)
        .equals("filters.search", "HARDWARE");
    app.get("/alpha/categories?search=nothing-like-this")
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("categories.data", 0);

    Ok(())
}

#[laravel::test]
async fn the_list_pages_by_fifty_with_relative_links(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    for n in 0..55 {
        category(&format!("Category {n:02}"), None).await?;
    }

    let page = app
        .get("/alpha/categories?search=category")
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia();
    page.has_count("categories.data", 50);
    let next = page
        .prop("categories.next_page_url")
        .and_then(|url| url.as_str())
        .unwrap()
        .to_owned();
    assert!(next.starts_with("/alpha/categories?"), "relative link, got {next}");
    assert!(next.contains("search=category"), "keeps the search, got {next}");

    app.get(next)
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .has_count("categories.data", 5)
        .equals("categories.data.0.name", "Category 50");

    Ok(())
}

#[laravel::test]
async fn viewing_categories_needs_categories_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let hardware = category("Hardware", None).await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["purchase_user"]).await?;

    app.get("/alpha/categories")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    app.get(format!("/alpha/categories/{}", hardware.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    app.get(format!("/alpha/categories/{}", hardware.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("categories/Form")
        .equals("category.name", "Hardware")
        .equals("category.path", "Hardware");

    Ok(())
}

#[laravel::test]
async fn the_parent_choices_leave_out_the_category_and_its_children(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let hardware = category("Hardware", None).await?;
    let fasteners = category("Fasteners", Some(&hardware)).await?;
    category("Bolts", Some(&fasteners)).await?;
    let paint = category("Paint", None).await?;

    app.get(format!("/alpha/categories/{}", hardware.id))
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("parents", 1)
        .equals("parents.0.value", paint.id.to_string())
        .equals("parents.0.label", "Paint");

    app.get("/alpha/categories/create")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .component("categories/Form")
        .has_count("parents", 4)
        .equals("parents.1.label", "Hardware / Fasteners");

    Ok(())
}

// --- Creating and editing -----------------------------------------------------------------

#[laravel::test]
async fn a_manager_creates_a_subcategory(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let hardware = category("Hardware", None).await?;

    app.post("/alpha/categories")
        .acting_as(&admin)
        .json(json!({ "name": "  Fasteners  ", "parent_id": hardware.id }))
        .await
        .assert_redirect();

    let fasteners = Category::query()
        .filter(Category::name.eq("Fasteners"))
        .first_or_fail()
        .await?;
    assert_eq!(fasteners.parent_id, Some(hardware.id));
    assert_eq!(
        Category::category_paths().await?.get(&fasteners.id).map(String::as_str),
        Some("Hardware / Fasteners")
    );

    Ok(())
}

#[laravel::test]
async fn creating_needs_categories_create(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;

    app.get("/alpha/categories/create")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    app.post("/alpha/categories")
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Hardware", "parent_id": null }))
        .await
        .assert_forbidden();
    assert_eq!(Category::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn renaming_needs_categories_edit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let hardware = category("Hardware", None).await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    let url = format!("/alpha/categories/{}", hardware.id);

    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Tools", "parent_id": null }))
        .await
        .assert_forbidden();
    assert_eq!(reload(&hardware).await?.name, "Hardware");

    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Tools", "parent_id": null }))
        .await
        .assert_redirect();
    assert_eq!(reload(&hardware).await?.name, "Tools");

    Ok(())
}

#[laravel::test]
async fn a_category_cannot_move_under_itself_or_its_children(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let hardware = category("Hardware", None).await?;
    let fasteners = category("Fasteners", Some(&hardware)).await?;
    let bolts = category("Bolts", Some(&fasteners)).await?;
    let url = format!("/alpha/categories/{}", hardware.id);

    for parent in [&hardware, &fasteners, &bolts] {
        app.put(&url)
            .acting_as(&admin)
            .json(json!({ "name": "Hardware", "parent_id": parent.id }))
            .await
            .assert_invalid(&["parent_id"]);
    }
    assert_eq!(reload(&hardware).await?.parent_id, None);

    // Moving a child up to the top is fine.
    app.put(format!("/alpha/categories/{}", bolts.id))
        .acting_as(&admin)
        .json(json!({ "name": "Bolts", "parent_id": null }))
        .await
        .assert_redirect();
    assert_eq!(reload(&bolts).await?.parent_id, None);

    Ok(())
}

#[laravel::test]
async fn names_are_unique_under_the_same_parent_ignoring_case(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let hardware = category("Hardware", None).await?;
    let electrical = category("Electrical", None).await?;
    category("Fasteners", Some(&hardware)).await?;

    app.post("/alpha/categories")
        .acting_as(&admin)
        .json(json!({ "name": "FASTENERS", "parent_id": hardware.id }))
        .await
        .assert_invalid(&["name"]);
    app.post("/alpha/categories")
        .acting_as(&admin)
        .json(json!({ "name": "hardware", "parent_id": null }))
        .await
        .assert_invalid(&["name"]);
    app.post("/alpha/categories")
        .acting_as(&admin)
        .json(json!({ "name": "Fasteners", "parent_id": electrical.id }))
        .await
        .assert_redirect();

    // Saving a category under its own name is not a clash with itself.
    app.put(format!("/alpha/categories/{}", hardware.id))
        .acting_as(&admin)
        .json(json!({ "name": "Hardware", "parent_id": null }))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn an_unknown_parent_or_a_blank_name_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;

    app.post("/alpha/categories")
        .acting_as(&admin)
        .json(json!({ "name": "Fasteners", "parent_id": 999_999 }))
        .await
        .assert_invalid(&["parent_id"]);
    app.post("/alpha/categories")
        .acting_as(&admin)
        .json(json!({ "name": "   ", "parent_id": null }))
        .await
        .assert_invalid(&["name"]);
    app.post("/alpha/categories")
        .acting_as(&admin)
        .json(json!({ "name": "x".repeat(101), "parent_id": null }))
        .await
        .assert_invalid(&["name"]);

    Ok(())
}

// --- Deleting -----------------------------------------------------------------------------

#[laravel::test]
async fn a_category_with_subcategories_or_products_cannot_be_deleted(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let hardware = category("Hardware", None).await?;
    let fasteners = category("Fasteners", Some(&hardware)).await?;
    let product = create!(Product::factory() { category_id: Some(fasteners.id) }).await?;

    for target in [&hardware, &fasteners] {
        app.delete(format!("/alpha/categories/{}", target.id))
            .acting_as(&admin)
            .json(json!({}))
            .await
            .assert_invalid(&["category"]);
    }
    assert_eq!(Category::query().count().await?, 2);

    product.delete().await?;
    app.delete(format!("/alpha/categories/{}", fasteners.id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect_to("/alpha/categories");
    assert!(Category::find(fasteners.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn deleting_needs_categories_delete(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let paint = category("Paint", None).await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;

    app.delete(format!("/alpha/categories/{}", paint.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert!(Category::find(paint.id).await?.is_some());

    Ok(())
}

// --- Companies and history ----------------------------------------------------------------

#[laravel::test]
async fn categories_are_shared_but_only_reached_through_your_own_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_user"]).await?;
    let hardware = category("Hardware", None).await?;

    // Beta sees the category made in the shared catalog.
    app.get("/beta/categories")
        .acting_as(&s.beta_user)
        .await
        .assert_inertia()
        .has_count("categories.data", 1);

    // An Alpha-only manager can't reach it, or change it, through Beta.
    support::assert_cannot_reach(&app, &s.alpha_user, "/beta/categories").await;
    support::assert_cannot_reach(&app, &s.alpha_user, &format!("/beta/categories/{}", hardware.id)).await;
    app.put(format!("/beta/categories/{}", hardware.id))
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Tools", "parent_id": null }))
        .await
        .assert_forbidden();
    app.delete(format!("/beta/categories/{}", hardware.id))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert_eq!(reload(&hardware).await?.name, "Hardware");

    Ok(())
}

#[laravel::test]
async fn a_rename_is_logged_in_the_editing_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let hardware = category("Hardware", None).await?;
    let fasteners = category("Fasteners", None).await?;
    let before = category_logs(&fasteners).await?.len();

    app.put(format!("/alpha/categories/{}", fasteners.id))
        .acting_as(&admin)
        .json(json!({ "name": "Bolts", "parent_id": hardware.id }))
        .await
        .assert_redirect();

    let logs = category_logs(&fasteners).await?;
    assert_eq!(logs.len(), before + 1, "one save, one entry");
    let log = logs.last().unwrap();
    assert_eq!(log.company_id, Some(s.alpha.id));
    assert_eq!(log.user_id, Some(admin.id));
    let fields: Vec<(&str, Option<&str>, Option<&str>)> = log
        .changes
        .0
        .iter()
        .map(|c| (c.field.as_str(), c.old.as_deref(), c.new.as_deref()))
        .collect();
    assert!(fields.contains(&("Name", Some("Fasteners"), Some("Bolts"))));
    assert!(fields.contains(&("Parent", None, Some("Hardware"))));

    app.get(format!("/alpha/categories/{}", fasteners.id))
        .acting_as(&admin)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .equals("history.0.event", "updated");

    Ok(())
}

#[laravel::test]
async fn a_name_with_a_slash_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager(&s.alpha).await?;
    let hardware = category("Hardware", None).await?;

    app.post("/alpha/categories")
        .acting_as(&admin)
        .json(json!({ "name": "Nuts / Bolts", "parent_id": null }))
        .await
        .assert_invalid_messages(&[("name", "can't contain \"/\"")]);
    app.put(format!("/alpha/categories/{}", hardware.id))
        .acting_as(&admin)
        .json(json!({ "name": "Hardware/Tools", "parent_id": null }))
        .await
        .assert_invalid(&["name"]);

    assert_eq!(reload(&hardware).await?.name, "Hardware");
    assert_eq!(Category::query().count().await?, 1);

    Ok(())
}
