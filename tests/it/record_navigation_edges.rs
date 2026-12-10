//! Tester: edges of the record page arrows (Sprint 10, slice 2). The arrows must walk exactly the
//! rows the list shows for the same query (every sort, Group by, filter and status, page by page),
//! never reach a record the user may not see, survive a tampered query string and stay inside the
//! company in the URL.

use crate::support::{
    assert_cannot_reach, customer, customer_and_supplier, gamma, manager_of, member_in, product, set_price_here,
    supplier, two_companies,
};
use app::models::{Category, Company, Partner, Product, User};
use laravel::db;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// The page's deferred `neighbours` (null when there are none).
async fn neighbours(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.missing("neighbours").deferred("neighbours", &["neighbours"]);
    let page = page.load_deferred_props().await;
    page.prop("neighbours").cloned().expect("a neighbours prop")
}

/// Every row id of a list, page after page, as the list page shows them. `query` has no `page`.
async fn list_ids(app: &Application, user: &User, path: &str, prop: &str, query: &str) -> Vec<i64> {
    let mut ids = Vec::new();
    let mut number = 1;
    loop {
        let separator = if query.is_empty() { "?" } else { "&" };
        let url = format!("{path}?{query}{separator}page={number}").replace("?&", "?");
        let response = app.get(&url).acting_as(user).await;
        let page = response.assert_ok().assert_inertia();
        let list = page.prop(prop).cloned().expect("the list");
        ids.extend(
            list["data"]
                .as_array()
                .expect("rows")
                .iter()
                .map(|row| row["id"].as_i64().unwrap()),
        );
        let last = list["last_page"].as_i64().unwrap_or(1);
        if number >= last {
            assert_eq!(
                ids.len() as i64,
                list["total"].as_i64().unwrap(),
                "{url}: every row once"
            );
            return ids;
        }
        number += 1;
    }
}

/// Checks that every record of the list for `query` gets the arrows the list implies: its
/// position, the ids before and after it, and the page (`per_page` rows each) it sits on.
async fn assert_arrows_follow_the_list(
    app: &Application,
    user: &User,
    path: &str,
    prop: &str,
    query: &str,
    per_page: usize,
) -> Vec<i64> {
    let ids = list_ids(app, user, path, prop, query).await;
    for (index, id) in ids.iter().enumerate() {
        let url = if query.is_empty() {
            format!("{path}/{id}")
        } else {
            format!("{path}/{id}?{query}")
        };
        let expected = json!({
            "position": index + 1,
            "total": ids.len(),
            "previousId": index.checked_sub(1).map(|before| ids[before]),
            "nextId": ids.get(index + 1),
            "page": index / per_page + 1,
        });
        assert_eq!(neighbours(app, user, &url).await, expected, "{url}");
    }
    ids
}

async fn shared_price(product: &Product, price: &str, currency: &str) -> laravel::Result<()> {
    let mut product = Product::find_or_fail(product.id).await?;
    let price = price.parse::<Decimal>().unwrap();
    app::audit::transaction(async || {
        update!(product {
            sale_price: Some(price.clone()),
            price_currency: Some(currency)
        })
        .await?;
        Ok(())
    })
    .await
}

/// About 30 Alpha products covering what the list orders and filters by: nested categories and
/// none, services, a company price, shared prices in PHP and USD and none, names that tie, one
/// hidden in Alpha and one archived.
async fn catalog(app: &Application, alpha: &Company, manager: &User) -> laravel::Result<(Product, Product)> {
    let hardware = create!(Category::factory() { name: "Hardware" }).await?;
    let fasteners = create!(Category::factory() { name: "Fasteners", parent_id: Some(hardware.id) }).await?;
    let paint = create!(Category::factory() { name: "Paint" }).await?;
    for n in 0..24 {
        let category = match n % 4 {
            0 => Some(hardware.id),
            1 => Some(fasteners.id),
            2 => Some(paint.id),
            _ => None,
        };
        let name = if n % 5 == 0 {
            "Twin".to_string()
        } else {
            format!("Part {n:02}")
        };
        let sku = format!("P-{n:02}");
        let product = if n % 3 == 0 {
            create!(Product::factory().service() { name: name, sku: sku, owner_company: alpha, category_id: category })
                .await?
        } else {
            create!(Product::factory() { name: name, sku: sku, owner_company: alpha, category_id: category }).await?
        };
        match n % 6 {
            0 => shared_price(&product, &format!("{}.50", n + 1), "PHP").await?,
            1 => shared_price(&product, "3.00", "USD").await?,
            2 => set_price_here(app, manager, "alpha", &product, json!(format!("{}.25", 30 - n))).await,
            _ => {}
        }
    }
    let hidden = product(alpha, "Part hidden", "P-H").await?;
    app.post(format!("/alpha/products/{}/company-archive", hidden.id))
        .acting_as(manager)
        .await
        .assert_redirect();
    let archived = product(alpha, "Part archived", "P-A").await?;
    app.post(format!("/alpha/products/{}/archive", archived.id))
        .acting_as(manager)
        .await
        .assert_redirect();
    Ok((hidden, archived))
}

// --- Products: the arrows walk exactly the list ------------------------------------------------

#[laravel::test]
async fn product_arrows_walk_exactly_the_lists_rows_for_every_sort_and_grouping(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@edges.test").await?;
    let (hidden, archived) = catalog(&app, &s.alpha, &ana).await?;

    for query in [
        "per_page=25",
        "per_page=25&sort=-name",
        "per_page=25&sort=-sku",
        "per_page=25&sort=price",
        "per_page=25&group_by=category&sort=-price",
        "per_page=25&group_by=type&sort=-name",
    ] {
        let ids = assert_arrows_follow_the_list(&app, &ana, "/alpha/products", "products", query, 25).await;
        assert_eq!(ids.len(), 24, "{query}");
        assert!(!ids.contains(&hidden.id) && !ids.contains(&archived.id), "{query}");
    }

    Ok(())
}

#[laravel::test]
async fn product_arrows_follow_the_category_type_and_status_filters(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@edges.test").await?;
    let (hidden, archived) = catalog(&app, &s.alpha, &ana).await?;
    let hardware = Category::query()
        .filter(Category::name.eq("Hardware"))
        .first_or_fail()
        .await?;

    // Hardware includes its subcategory Fasteners: 12 of the 24.
    let ids = assert_arrows_follow_the_list(
        &app,
        &ana,
        "/alpha/products",
        "products",
        &format!("category={}&per_page=25", hardware.id),
        25,
    )
    .await;
    assert_eq!(ids.len(), 12);
    let services =
        assert_arrows_follow_the_list(&app, &ana, "/alpha/products", "products", "type=service&sort=-sku", 50).await;
    assert_eq!(services.len(), 8);

    let only_hidden =
        assert_arrows_follow_the_list(&app, &ana, "/alpha/products", "products", "status=hidden", 50).await;
    assert_eq!(only_hidden, vec![hidden.id]);
    let only_archived =
        assert_arrows_follow_the_list(&app, &ana, "/alpha/products", "products", "status=archived", 50).await;
    assert_eq!(only_archived, vec![archived.id]);
    let all =
        assert_arrows_follow_the_list(&app, &ana, "/alpha/products", "products", "status=all&per_page=25", 25).await;
    assert_eq!(all.len(), 26);

    Ok(())
}

#[laravel::test]
async fn products_with_the_same_name_keep_a_stable_order_by_id(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@edges.test").await?;
    let first = product(&s.alpha, "Washer", "W-1").await?;
    let second = product(&s.alpha, "Washer", "W-2").await?;
    let third = product(&s.alpha, "Washer", "W-3").await?;

    for sort in ["", "?sort=-name"] {
        let place = neighbours(&app, &ana, &format!("/alpha/products/{}{sort}", second.id)).await;
        assert_eq!(place["previousId"], first.id, "{sort}");
        assert_eq!(place["nextId"], third.id, "{sort}");
    }

    Ok(())
}

// --- Products: tampered and odd queries --------------------------------------------------------

#[laravel::test]
async fn a_tampered_list_query_still_opens_the_product_page_on_the_default_list(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@edges.test").await?;
    let a = product(&s.alpha, "Anchor", "AN").await?;
    let b = product(&s.alpha, "Bracket", "BR").await?;
    let c = product(&s.alpha, "Clamp", "CL").await?;
    let default = json!({ "position": 2, "total": 3, "previousId": a.id, "nextId": c.id, "page": 1 });

    for query in [
        "per_page=7",
        "per_page=abc",
        "per_page=-1",
        "per_page=99999999999999999999999",
        "sort=id;drop%20table%20products",
        "sort=bogus&status=bogus&group_by=bogus",
        "type=gadget",
        "category=abc",
        "page=zz",
        "search=",
        "search[]=x",
        "status[]=all",
        "group_by=category&sort=price%27",
    ] {
        assert_eq!(
            neighbours(&app, &ana, &format!("/alpha/products/{}?{query}", b.id)).await,
            default,
            "{query}"
        );
    }
    assert_eq!(Product::query().count().await?, 3);

    Ok(())
}

#[laravel::test]
async fn an_unknown_category_filter_gives_no_arrows_and_no_error(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@edges.test").await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;

    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}?category=999999", bolt.id)).await,
        Value::Null
    );
    // Group by category with no categories at all still lists by name.
    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}?group_by=category", bolt.id)).await["total"],
        1
    );

    Ok(())
}

#[laravel::test]
async fn a_long_or_odd_product_search_matches_the_list(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@edges.test").await?;
    product(&s.alpha, "100% cotton rag", "R-1").await?;
    product(&s.alpha, "Rag_cloth", "R-2").await?;
    product(&s.alpha, "Ragged edge", "R-3").await?;

    // LIKE wildcards are searched for literally, as the list does.
    for search in ["%25", "_", "rag", "%E2%9C%93", &"x".repeat(101)] {
        assert_arrows_follow_the_list(
            &app,
            &ana,
            "/alpha/products",
            "products",
            &format!("search={search}"),
            50,
        )
        .await;
    }

    Ok(())
}

#[laravel::test]
async fn a_search_with_spaces_as_the_list_links_encode_it_keeps_the_arrows(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@edges.test").await?;
    let a = product(&s.alpha, "Bolt M8 & nut", "B-1").await?;
    let b = product(&s.alpha, "Bolt M8 & washer", "B-2").await?;
    product(&s.alpha, "Bolt M10", "B-3").await?;

    // `URLSearchParams` (the row links) writes a space as `+`.
    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}?search=bolt+m8+%26", b.id)).await,
        json!({ "position": 2, "total": 2, "previousId": a.id, "nextId": null, "page": 1 })
    );

    Ok(())
}

#[laravel::test]
async fn saving_and_hiding_a_contacts_settings_go_back_with_the_query(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = member_in(
        &s.alpha,
        "Mona Manager",
        "mona@edges.test",
        &["sales_manager", "purchase_manager"],
    )
    .await?;
    let acme = customer_and_supplier(&s.alpha, "Acme").await?;
    let page = format!(
        "/alpha/contacts/{}?search=ac&role=supplier&status=all&per_page=25&page=1",
        acme.id
    );

    app.put(format!("/alpha/contacts/{}/settings", acme.id))
        .acting_as(&manager)
        .from(page.as_str())
        .json(json!({ "customer_payment_days": 30, "supplier_payment_days": null, "notes": null }))
        .await
        .assert_redirect_to(page.as_str());
    app.post(format!("/alpha/contacts/{}/company-archive", acme.id))
        .acting_as(&manager)
        .from(page.as_str())
        .await
        .assert_redirect_to(page.as_str());
    // `status=all` still holds the hidden contact.
    assert_eq!(neighbours(&app, &manager, &page).await["total"], 1);

    Ok(())
}

// --- Products: who may see the arrows, and whose list ------------------------------------------

#[laravel::test]
async fn betas_hidden_list_never_holds_alphas_hidden_products(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@edges.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@edges.test").await?;
    let alpha_hidden = product(&s.alpha, "Bolt A", "B-A").await?;
    let beta_hidden = product(&s.alpha, "Bolt B", "B-B").await?;
    app.post(format!("/alpha/products/{}/company-archive", alpha_hidden.id))
        .acting_as(&ana)
        .await
        .assert_redirect();
    app.post(format!("/beta/products/{}/company-archive", beta_hidden.id))
        .acting_as(&ben)
        .await
        .assert_redirect();

    // Beta's hidden list holds only Beta's: Alpha's hidden product has no arrows there.
    assert_eq!(
        neighbours(&app, &ben, &format!("/beta/products/{}?status=hidden", alpha_hidden.id)).await,
        Value::Null
    );
    assert_eq!(
        neighbours(&app, &ben, &format!("/beta/products/{}?status=hidden", beta_hidden.id)).await,
        json!({ "position": 1, "total": 1, "previousId": null, "nextId": null, "page": 1 })
    );
    assert_eq!(
        neighbours(&app, &ana, &format!("/alpha/products/{}?status=hidden", beta_hidden.id)).await,
        Value::Null
    );

    Ok(())
}

#[laravel::test]
async fn a_super_admin_outside_the_company_gets_the_arrows(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@edges.test", is_super_admin: true }).await?;
    let a = product(&s.alpha, "Anchor", "AN").await?;
    let b = product(&s.alpha, "Bracket", "BR").await?;
    let acme = customer(&s.alpha, "Acme").await?;
    let bravo = supplier(&s.alpha, "Bravo").await?;

    assert_eq!(
        neighbours(&app, &admin, &format!("/alpha/products/{}?sort=-name", a.id)).await,
        json!({ "position": 2, "total": 2, "previousId": b.id, "nextId": null, "page": 1 })
    );
    // Both roles.
    assert_eq!(
        neighbours(&app, &admin, &format!("/alpha/contacts/{}", acme.id)).await,
        json!({ "position": 1, "total": 2, "previousId": null, "nextId": bravo.id, "page": 1 })
    );

    Ok(())
}

#[laravel::test]
async fn a_company_the_user_isnt_in_is_closed_with_any_list_query(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let other = gamma().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@edges.test").await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;
    let acme = customer(&s.alpha, "Acme").await?;

    for query in [
        "",
        "?status=all",
        "?status=hidden&group_by=category&per_page=25",
        "?search=bolt&sort=-price",
    ] {
        assert_cannot_reach(&app, &ana, &format!("/{}/products/{}{query}", other.code, bolt.id)).await;
        assert_cannot_reach(&app, &ana, &format!("/{}/contacts/{}{query}", other.code, acme.id)).await;
        assert_cannot_reach(&app, &ana, &format!("/beta/products/{}{query}", bolt.id)).await;
        assert_cannot_reach(&app, &ana, &format!("/beta/contacts/{}{query}", acme.id)).await;
    }

    Ok(())
}

#[laravel::test]
async fn a_partial_reload_of_the_arrows_is_refused_without_products_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let nobody = member_in(&s.alpha, "Ned Nobody", "ned@edges.test", &[]).await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;
    let version = {
        let viewer = member_in(&s.alpha, "Vic Viewer", "vic@edges.test", &["inventory_user"]).await?;
        let response = app.get(format!("/alpha/products/{}", bolt.id)).acting_as(&viewer).await;
        response.assert_ok().assert_inertia().page().version.clone()
    };

    // The request the browser sends for the deferred group, made by hand.
    let response = app
        .get(format!("/alpha/products/{}?status=all", bolt.id))
        .acting_as(&nobody)
        .header("x-inertia", "true")
        .header("x-inertia-version", version.as_str())
        .header("x-inertia-partial-component", "products/Form")
        .header("x-inertia-partial-data", "neighbours")
        .await;
    response.assert_forbidden();
    assert!(!response.text().contains("previousId"));

    Ok(())
}

// --- Contacts ------------------------------------------------------------------------------------

/// Alpha contacts of every role and status, and Beta's hidden one: Acme, Bravo, Corp, Delta, Echo
/// (supplier, archived), Foxtrot (customer, archived), Golf (supplier, hidden in Alpha), Hotel
/// (customer, hidden in Alpha), India (both).
async fn contacts(app: &Application, alpha: &Company, manager: &User) -> laravel::Result<()> {
    customer(alpha, "Acme").await?;
    supplier(alpha, "Bravo").await?;
    customer_and_supplier(alpha, "Corp").await?;
    customer(alpha, "Delta").await?;
    let echo = supplier(alpha, "Echo").await?;
    let foxtrot = customer(alpha, "Foxtrot").await?;
    let golf = supplier(alpha, "Golf").await?;
    let hotel = customer(alpha, "Hotel").await?;
    customer_and_supplier(alpha, "India").await?;
    for partner in [&echo, &foxtrot] {
        let mut partner = Partner::find_or_fail(partner.id).await?;
        app::audit::transaction(async || {
            update!(partner { active: false }).await?;
            Ok(())
        })
        .await?;
    }
    for partner in [&golf, &hotel] {
        app.post(format!("/alpha/contacts/{}/company-archive", partner.id))
            .acting_as(manager)
            .await
            .assert_redirect();
    }
    Ok(())
}

async fn partner_named(name: &str) -> laravel::Result<Partner> {
    Partner::query().filter(Partner::name.eq(name)).first_or_fail().await
}

async fn names(ids: &[i64]) -> laravel::Result<Vec<String>> {
    let mut names = Vec::new();
    for id in ids {
        names.push(Partner::find_or_fail(*id).await?.name);
    }
    Ok(names)
}

#[laravel::test]
async fn a_sales_users_contact_arrows_skip_supplier_only_contacts_in_every_status(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = member_in(
        &s.alpha,
        "Mona Manager",
        "mona@edges.test",
        &["sales_manager", "purchase_manager"],
    )
    .await?;
    let carl = member_in(&s.alpha, "Carl Sales", "carl@edges.test", &["sales_own"]).await?;
    contacts(&app, &s.alpha, &manager).await?;

    for (query, expected) in [
        ("", vec!["Acme", "Corp", "Delta", "India"]),
        ("status=all", vec!["Acme", "Corp", "Delta", "Foxtrot", "Hotel", "India"]),
        ("status=archived&sort=-name", vec!["Foxtrot"]),
        ("status=hidden", vec!["Hotel"]),
        ("role=supplier", vec!["Corp", "India"]),
        ("role=supplier&status=all&sort=-name", vec!["India", "Corp"]),
        ("search=o&status=all", vec!["Corp", "Foxtrot", "Hotel"]),
    ] {
        let ids = assert_arrows_follow_the_list(&app, &carl, "/alpha/contacts", "partners", query, 50).await;
        assert_eq!(names(&ids).await?, expected, "{query}");
    }

    // A supplier-only contact is closed to him even with a list query that would hold it.
    for name in ["Bravo", "Echo", "Golf"] {
        let bravo = partner_named(name).await?;
        app.get(format!("/alpha/contacts/{}?role=supplier&status=all", bravo.id))
            .acting_as(&carl)
            .await
            .assert_forbidden();
    }

    Ok(())
}

#[laravel::test]
async fn a_buyers_contact_arrows_skip_customer_only_contacts(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = member_in(
        &s.alpha,
        "Mona Manager",
        "mona@edges.test",
        &["sales_manager", "purchase_manager"],
    )
    .await?;
    let buyer = member_in(&s.alpha, "Pia Buyer", "pia@edges.test", &["purchase_user"]).await?;
    contacts(&app, &s.alpha, &manager).await?;

    let ids = assert_arrows_follow_the_list(
        &app,
        &buyer,
        "/alpha/contacts",
        "partners",
        "status=all&role=customer",
        50,
    )
    .await;
    assert_eq!(names(&ids).await?, vec!["Corp", "India"]);
    let ids = assert_arrows_follow_the_list(&app, &buyer, "/alpha/contacts", "partners", "", 50).await;
    assert_eq!(names(&ids).await?, vec!["Bravo", "Corp", "India"]);

    Ok(())
}

#[laravel::test]
async fn contact_arrows_cross_a_page_boundary(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = member_in(&s.alpha, "Mona Manager", "mona@edges.test", &["sales_manager"]).await?;
    for n in 1..=27 {
        customer(&s.alpha, &format!("Customer {n:02}")).await?;
    }

    let ids = assert_arrows_follow_the_list(&app, &manager, "/alpha/contacts", "partners", "per_page=25", 25).await;
    assert_eq!(ids.len(), 27);
    let p26 = partner_named("Customer 26").await?;
    assert_eq!(
        neighbours(
            &app,
            &manager,
            &format!("/alpha/contacts/{}?per_page=25&page=1", p26.id)
        )
        .await["page"],
        2
    );

    Ok(())
}

#[laravel::test]
async fn a_tampered_list_query_still_opens_the_contact_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = member_in(&s.alpha, "Mona Manager", "mona@edges.test", &["sales_manager"]).await?;
    let a = customer(&s.alpha, "Acme").await?;
    let b = customer(&s.alpha, "Bolt Co").await?;
    let default = json!({ "position": 2, "total": 2, "previousId": a.id, "nextId": null, "page": 1 });

    for query in [
        "role=bogus",
        "status=bogus&sort=price",
        "per_page=0",
        "per_page=abc",
        "role[]=supplier",
        "search=",
        "page=-3",
    ] {
        assert_eq!(
            neighbours(&app, &manager, &format!("/alpha/contacts/{}?{query}", b.id)).await,
            default,
            "{query}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_list_over_ten_thousand_contacts_gives_no_arrows(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let manager = member_in(&s.alpha, "Mona Manager", "mona@edges.test", &["sales_manager"]).await?;
    let owner_id = s.alpha.id;
    db::query!(
        "INSERT INTO partners (name, is_customer, is_supplier, active, owner_company_id, created_at, updated_at) \
         SELECT 'Customer ' || lpad(n::text, 5, '0'), true, false, true, {owner_id}, now(), now() \
         FROM generate_series(1, 10001) AS n"
    )
    .statement()
    .await?;
    let first = partner_named("Customer 00001").await?;

    assert_eq!(
        neighbours(&app, &manager, &format!("/alpha/contacts/{}", first.id)).await,
        Value::Null
    );
    // Searched down to 9,999 ("Customer 0…"), the arrows come back; the last is on page 200.
    let last = partner_named("Customer 09999").await?;
    assert_eq!(
        neighbours(
            &app,
            &manager,
            &format!("/alpha/contacts/{}?search=Customer%200", last.id)
        )
        .await,
        json!({ "position": 9999, "total": 9999, "previousId": partner_named("Customer 09998").await?.id,
                "nextId": null, "page": 200 })
    );

    Ok(())
}
