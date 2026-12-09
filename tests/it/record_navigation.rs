//! Previous/next arrows on the product and contact pages (Sprint 30, slice 2): the record's place
//! in the list it was opened from, sent as a deferred `neighbours` prop, and the saves that keep
//! the list's query by redirecting back.

use crate::support::{
    assert_cannot_reach, contact_edit_form, customer, customer_and_supplier, edit_form, manager_of, member_in, product,
    sales_managers, supplier, two_companies,
};
use app::models::{Category, Company, Partner, Product, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// The page's `neighbours` as the browser loads them after the page (null when there are none).
async fn neighbours(app: &Application, user: &User, url: &str) -> Value {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    page.missing("neighbours").deferred("neighbours", &["neighbours"]);
    let page = page.load_deferred_props().await;
    page.prop("neighbours").cloned().expect("a neighbours prop")
}

fn place(position: i64, total: i64, previous: Option<i64>, next: Option<i64>, page: i64) -> Value {
    json!({ "position": position, "total": total, "previousId": previous, "nextId": next, "page": page })
}

/// `count` stocked products owned by `owner`, named `{prefix} 001..` (padded, so they sort by
/// number), written straight to the table: thousands through the model would take minutes, and
/// they need no history here.
async fn bulk_products(owner: &Company, prefix: &str, count: i64) -> laravel::Result<()> {
    let owner_id = owner.id;
    db::query!(
        "INSERT INTO products (name, sku, product_type, unit_category_id, stock_unit_id, purchase_unit_id, \
         owner_company_id, active, created_at, updated_at) \
         SELECT {prefix} || ' ' || lpad(n::text, 5, '0'), {prefix} || '-' || n, 'stocked', 1, 1, 1, {owner_id}, \
         true, now(), now() \
         FROM generate_series(1, {count}) AS n"
    )
    .statement()
    .await?;
    Ok(())
}

async fn named(name: &str) -> laravel::Result<Product> {
    Product::query().filter(Product::name.eq(name)).first_or_fail().await
}

// --- Products --------------------------------------------------------------------------------

#[laravel::test]
async fn product_arrows_follow_the_lists_search_and_sort(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@nav.test").await?;
    let a = product(&s.alpha, "Bolt A", "B-A").await?;
    let b = product(&s.alpha, "Bolt B", "B-B").await?;
    let c = product(&s.alpha, "Bolt C", "B-C").await?;
    let d = product(&s.alpha, "Bolt D", "B-D").await?;
    product(&s.alpha, "Nut", "N-1").await?;

    // Z–A: D, C, B, A; the nut doesn't match.
    let query = "?search=bolt&sort=-name";
    let url = |product: &Product| format!("/alpha/products/{}{query}", product.id);
    assert_eq!(
        neighbours(&app, &ana, &url(&c)).await,
        place(2, 4, Some(d.id), Some(b.id), 1)
    );
    assert_eq!(neighbours(&app, &ana, &url(&d)).await, place(1, 4, None, Some(c.id), 1));
    assert_eq!(neighbours(&app, &ana, &url(&a)).await, place(4, 4, Some(b.id), None, 1));

    Ok(())
}

#[laravel::test]
async fn product_arrows_cross_a_page_boundary_and_name_the_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@nav.test").await?;
    bulk_products(&s.alpha, "Item", 30).await?;
    let (p25, p26, p27) = (
        named("Item 00025").await?,
        named("Item 00026").await?,
        named("Item 00027").await?,
    );

    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}?per_page=25&page=1", p26.id)).await,
        place(26, 30, Some(p25.id), Some(p27.id), 2)
    );
    // The default page size is 50: the same record is on page 1.
    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}", p26.id)).await["page"],
        1
    );

    Ok(())
}

#[laravel::test]
async fn product_arrows_follow_group_by_category(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@nav.test").await?;
    let hardware = create!(Category::factory() { name: "Hardware" }).await?;
    let paint = create!(Category::factory() { name: "Paint" }).await?;
    // By name alone: Apple, Brush, Cable, Drill. Grouped: Hardware (Cable, Drill), Paint (Apple,
    // Brush), then no category.
    let apple =
        create!(Product::factory() { name: "Apple", sku: "AP", owner_company: &s.alpha, category_id: Some(paint.id) })
            .await?;
    let brush =
        create!(Product::factory() { name: "Brush", sku: "BR", owner_company: &s.alpha, category_id: Some(paint.id) })
            .await?;
    let cable = create!(Product::factory() { name: "Cable", sku: "CA", owner_company: &s.alpha, category_id: Some(hardware.id) }).await?;
    let drill = create!(Product::factory() { name: "Drill", sku: "DR", owner_company: &s.alpha, category_id: Some(hardware.id) }).await?;
    let loose = product(&s.alpha, "Aaa Loose", "LO").await?;

    let url = |product: &Product| format!("/alpha/products/{}?group_by=category", product.id);
    assert_eq!(
        neighbours(&app, &ana, &url(&drill)).await,
        place(2, 5, Some(cable.id), Some(apple.id), 1)
    );
    assert_eq!(
        neighbours(&app, &ana, &url(&brush)).await,
        place(4, 5, Some(apple.id), Some(loose.id), 1)
    );
    assert_eq!(
        neighbours(&app, &ana, &url(&loose)).await,
        place(5, 5, Some(brush.id), None, 1)
    );

    Ok(())
}

#[laravel::test]
async fn a_product_opened_without_a_list_query_follows_the_default_list(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@nav.test").await?;
    let a = product(&s.alpha, "Alpha Bolt", "AB").await?;
    let hidden = product(&s.alpha, "Beta Bolt", "BB").await?;
    let c = product(&s.alpha, "Gamma Bolt", "GB").await?;
    app.post(format!("/alpha/products/{}/company-archive", hidden.id))
        .acting_as(&ana)
        .await
        .assert_redirect();

    // Active here, by name: the hidden one is skipped.
    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}", c.id)).await,
        place(2, 2, Some(a.id), None, 1)
    );
    // Opened anyway (a link, ⌘K), the hidden product isn't in the list: no arrows.
    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}", hidden.id)).await,
        Value::Null
    );
    // With the list's status filter it is.
    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}?status=hidden", hidden.id)).await,
        place(1, 1, None, None, 1)
    );

    Ok(())
}

#[laravel::test]
async fn alphas_hidden_products_are_betas_neighbours(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@nav.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@nav.test").await?;
    let a = product(&s.alpha, "Bolt A", "B-A").await?;
    let b = product(&s.alpha, "Bolt B", "B-B").await?;
    let c = product(&s.alpha, "Bolt C", "B-C").await?;
    app.post(format!("/alpha/products/{}/company-archive", b.id))
        .acting_as(&ana)
        .await
        .assert_redirect();

    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}", a.id)).await,
        place(1, 2, None, Some(c.id), 1)
    );
    assert_eq!(
        neighbours(&app, &ben, &format!("/beta/products/{}", a.id)).await,
        place(1, 3, None, Some(b.id), 1)
    );

    Ok(())
}

#[laravel::test]
async fn archiving_from_the_page_drops_the_arrows_and_goes_back_with_the_query(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@nav.test").await?;
    product(&s.alpha, "Bolt A", "B-A").await?;
    let b = product(&s.alpha, "Bolt B", "B-B").await?;
    let page = format!("/alpha/products/{}?search=bolt&sort=-name&page=1", b.id);

    app.post(format!("/alpha/products/{}/archive", b.id))
        .acting_as(&ana)
        .from(page.as_str())
        .await
        .assert_redirect_to(page.as_str());

    assert_eq!(neighbours(&app, &ana, &page).await, Value::Null);

    Ok(())
}

#[laravel::test]
async fn a_list_over_ten_thousand_products_gives_no_arrows(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@nav.test").await?;
    bulk_products(&s.alpha, "Item", 10_001).await?;
    let first = named("Item 00001").await?;

    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}", first.id)).await,
        Value::Null
    );
    // Searched down to fewer, the arrows come back.
    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}?search=Item%200000", first.id)).await,
        place(1, 9, None, Some(named("Item 00002").await?.id), 1)
    );

    Ok(())
}

#[laravel::test]
async fn saving_and_hiding_a_product_go_back_to_the_page_with_its_query(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@nav.test").await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;
    let page = format!(
        "/alpha/products/{}?search=bol&group_by=type&per_page=25&page=1",
        bolt.id
    );

    app.put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&ana)
        .from(page.as_str())
        .json(edit_form(&bolt, json!({ "name": "Bolt M8" })))
        .await
        .assert_redirect_to(page.as_str());
    app.put(format!("/alpha/products/{}/settings", bolt.id))
        .acting_as(&ana)
        .from(page.as_str())
        .json(json!({ "average_cost": null, "sale_price": "4.50", "reorder_level": null, "purchase_unit_id": null }))
        .await
        .assert_redirect_to(page.as_str());
    app.post(format!("/alpha/products/{}/company-archive", bolt.id))
        .acting_as(&ana)
        .from(page.as_str())
        .await
        .assert_redirect_to(page.as_str());

    Ok(())
}

#[laravel::test]
async fn product_arrows_stay_in_the_users_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@nav.test").await?;
    let bolt = product(&s.beta, "Bolt", "B-1").await?;

    assert_cannot_reach(
        &app,
        &ana,
        &format!("/beta/products/{}?search=bolt&sort=-name", bolt.id),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn product_arrows_need_products_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;
    let nobody = member_in(&s.alpha, "Ned Nobody", "ned@nav.test", &[]).await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@nav.test", &["inventory_user"]).await?;
    let url = format!("/alpha/products/{}?search=bolt", bolt.id);

    app.get(&url).acting_as(&nobody).await.assert_forbidden();
    assert_eq!(neighbours(&app, &viewer, &url).await, place(1, 1, None, None, 1));

    Ok(())
}

#[laravel::test]
async fn a_product_search_over_100_characters_is_cut_not_ignored(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@nav.test").await?;
    let long = product(&s.alpha, &format!("{}Z", "a".repeat(100)), "L-1").await?;
    product(&s.alpha, "Other", "O-1").await?;
    // 101 characters: the first 100 match the long name; ignoring the search would list both.
    let query = format!("search={}b", "a".repeat(100));

    let response = app.get(format!("/alpha/products?{query}")).acting_as(&ana).await;
    response
        .assert_ok()
        .assert_inertia()
        .has_count("products.data", 1)
        .equals("products.data.0.id", long.id);
    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}?{query}", long.id)).await,
        place(1, 1, None, None, 1)
    );

    Ok(())
}

// --- Contacts --------------------------------------------------------------------------------

#[laravel::test]
async fn contact_arrows_follow_the_list_and_skip_what_a_sales_user_may_not_see(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let carl = member_in(&s.alpha, "Carl Sales", "carl@nav.test", &["sales_own"]).await?;
    let dana = member_in(&s.alpha, "Dana Buyer", "dana@nav.test", &["sales_own", "purchase_user"]).await?;
    let acme = customer(&s.alpha, "Acme").await?;
    let bravo = supplier(&s.alpha, "Bravo Supply").await?;
    let corp = customer_and_supplier(&s.alpha, "Corp").await?;
    let delta = customer(&s.alpha, "Delta").await?;

    // Customers only: Acme, Corp, Delta.
    assert_eq!(
        neighbours(&app, &carl, &format!("/alpha/contacts/{}", corp.id)).await,
        place(2, 3, Some(acme.id), Some(delta.id), 1)
    );
    // Both roles: Acme, Bravo, Corp, Delta.
    assert_eq!(
        neighbours(&app, &dana, &format!("/alpha/contacts/{}", corp.id)).await,
        place(3, 4, Some(bravo.id), Some(delta.id), 1)
    );
    // Z–A with a role filter.
    assert_eq!(
        neighbours(
            &app,
            &dana,
            &format!("/alpha/contacts/{}?role=supplier&sort=-name", bravo.id)
        )
        .await,
        place(2, 2, Some(corp.id), None, 1)
    );

    Ok(())
}

#[laravel::test]
async fn contact_arrows_drop_a_contact_hidden_from_its_page(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme").await?;
    let corp = customer(&s.alpha, "Corp").await?;
    let page = format!("/alpha/contacts/{}?search=c&per_page=25&page=1", corp.id);

    assert_eq!(
        neighbours(&app, &s.alpha_user, &page).await,
        place(2, 2, Some(acme.id), None, 1)
    );
    app.post(format!("/alpha/contacts/{}/company-archive", corp.id))
        .acting_as(&s.alpha_user)
        .from(page.as_str())
        .await
        .assert_redirect_to(page.as_str());

    assert_eq!(neighbours(&app, &s.alpha_user, &page).await, Value::Null);
    // Beta still lists it.
    assert_eq!(
        neighbours(&app, &s.beta_user, &format!("/beta/contacts/{}", corp.id)).await,
        place(2, 2, Some(acme.id), None, 1)
    );

    Ok(())
}

#[laravel::test]
async fn saving_and_archiving_a_contact_go_back_to_the_page_with_its_query(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme").await?;
    let page = format!("/alpha/contacts/{}?search=ac&sort=-name&page=1", acme.id);

    app.put(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&s.alpha_user)
        .from(page.as_str())
        .json(contact_edit_form(&acme, json!({ "name": "Acme Trading" })))
        .await
        .assert_redirect_to(page.as_str());
    app.post(format!("/alpha/contacts/{}/archive", acme.id))
        .acting_as(&s.alpha_user)
        .from(page.as_str())
        .await
        .assert_redirect_to(page.as_str());
    assert!(!Partner::find_or_fail(acme.id).await?.active);

    Ok(())
}

#[laravel::test]
async fn contact_arrows_stay_in_the_users_company(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.beta, "Acme").await?;

    assert_cannot_reach(&app, &s.alpha_user, &format!("/beta/contacts/{}?search=acme", acme.id)).await;

    Ok(())
}

#[laravel::test]
async fn a_supplier_only_contact_stays_closed_to_a_sales_user_with_a_list_query(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let carl = member_in(&s.alpha, "Carl Sales", "carl@nav.test", &["sales_own"]).await?;
    let bravo = supplier(&s.alpha, "Bravo Supply").await?;

    app.get(format!("/alpha/contacts/{}?role=supplier", bravo.id))
        .acting_as(&carl)
        .await
        .assert_forbidden();

    Ok(())
}
