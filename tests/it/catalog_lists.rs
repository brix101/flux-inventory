use crate::support;

use crate::support::{TwoCompanies, assert_cannot_reach, join, put_in_groups, two_companies};
use app::models::{Category, Company, CompanyProduct, Product, Unit, UnitCategory, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Both members can manage the catalog in their own company.
async fn managers() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager"]).await?;
    Ok(s)
}

async fn category(name: &str, parent: Option<&Category>) -> laravel::Result<Category> {
    create!(Category::factory() { name: name, parent_id: parent.map(|p| p.id) }).await
}

/// A stocked product owned by `owner`, with a fixed name and SKU, in `category`.
async fn item(owner: &Company, name: &str, sku: &str, category: Option<&Category>) -> laravel::Result<Product> {
    create!(Product::factory() {
        name: name,
        sku: sku,
        owner_company: owner,
        category_id: category.map(|c| c.id),
    })
    .await
}

/// `count` products named "{prefix} 00", "{prefix} 01", ... with SKUs "{prefix}-00", ...
async fn items(owner: &Company, prefix: &str, count: usize, category: Option<&Category>) -> laravel::Result<()> {
    for n in 0..count {
        item(
            owner,
            &format!("{prefix} {n:02}"),
            &format!("{prefix}-{n:02}"),
            category,
        )
        .await?;
    }
    Ok(())
}

/// The list page's props as `user` sees them.
async fn props(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let mut props = json!({});
    for key in ["products", "categories", "units", "groups", "filters"] {
        props[key] = page.prop(key).cloned().unwrap_or(Value::Null);
    }
    props
}

fn rows<'a>(props: &'a Value, list: &str) -> &'a [Value] {
    props[list]["data"].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn field(rows: &[Value], key: &str) -> Vec<String> {
    rows.iter()
        .map(|row| row[key].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The `groups` prop as (key, label, count).
fn groups(props: &Value) -> Vec<(String, String, i64)> {
    props["groups"]
        .as_array()
        .map(|groups| {
            groups
                .iter()
                .map(|group| {
                    (
                        group["key"].as_str().unwrap_or_default().to_owned(),
                        group["label"].as_str().unwrap_or_default().to_owned(),
                        group["count"].as_i64().unwrap_or(-1),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Every non-gap page link of a numbered page.
fn link_urls(page: &Value) -> Vec<String> {
    page["links"]
        .as_array()
        .expect("numbered page links")
        .iter()
        .filter_map(|link| link["url"].as_str().map(str::to_owned))
        .collect()
}

// --- Numbered pages and page size ---------------------------------------------------------

#[laravel::test]
async fn per_page_takes_25_50_or_100_and_falls_back_to_50(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    items(&s.alpha, "Bolt", 110, None).await?;

    for (url, expected) in [
        ("/alpha/products?per_page=25", 25),
        ("/alpha/products?per_page=50", 50),
        ("/alpha/products?per_page=100", 100),
        ("/alpha/products", 50),
        ("/alpha/products?per_page=7", 50),
        ("/alpha/products?per_page=abc", 50),
    ] {
        let props = props(&app, &s.alpha_user, url).await;
        assert_eq!(rows(&props, "products").len(), expected, "{url}");
        assert_eq!(props["products"]["per_page"], expected, "{url}");
        assert_eq!(props["products"]["total"], 110, "{url}");
    }

    // A refused size never reaches the links.
    let props = props(&app, &s.alpha_user, "/alpha/products?per_page=7").await;
    for url in link_urls(&props["products"]) {
        assert!(!url.contains("per_page"), "dropped per_page, got {url}");
    }

    Ok(())
}

#[laravel::test]
async fn page_links_keep_every_filter_and_stay_relative(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let hardware = category("Hardware", None).await?;
    items(&s.alpha, "Bolt", 60, Some(&hardware)).await?;
    item(&s.alpha, "Washer", "W-1", Some(&hardware)).await?;

    let url = format!(
        "/alpha/products?search=bolt&category={}&type=stocked&status=active&sort=-sku&group_by=type&per_page=25",
        hardware.id
    );
    let response = app.get(&url).acting_as(&s.alpha_user).header("host", "evil.test").await;
    let page = response.assert_ok().assert_inertia();
    let products = page.prop("products").cloned().expect("products");
    assert_eq!(products["total"], 60);
    assert_eq!(products["last_page"], 3);

    let urls = link_urls(&products);
    assert!(!urls.is_empty());
    for link in urls {
        assert!(link.starts_with("/alpha/products?"), "relative link, got {link}");
        for kept in [
            "search=bolt",
            &format!("category={}", hardware.id),
            "type=stocked",
            "status=active",
            "sort=-sku",
            "group_by=type",
            "per_page=25",
        ] {
            assert!(link.contains(kept), "{link} keeps {kept}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn the_last_page_has_the_rest_and_a_page_past_the_end_is_empty(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    items(&s.alpha, "Bolt", 60, None).await?;

    let last = props(&app, &s.alpha_user, "/alpha/products?per_page=25&page=3").await;
    assert_eq!(field(rows(&last, "products"), "sku")[0], "Bolt-50");
    assert_eq!(rows(&last, "products").len(), 10);
    assert_eq!(last["products"]["last_page"], 3);
    assert_eq!(last["products"]["next_page_url"], Value::Null);

    let past = props(&app, &s.alpha_user, "/alpha/products?per_page=25&page=9").await;
    assert!(rows(&past, "products").is_empty());
    assert_eq!(past["products"]["total"], 60);

    Ok(())
}

#[laravel::test]
async fn categories_and_units_have_numbered_pages(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    for n in 0..30 {
        category(&format!("Category {n:02}"), None).await?;
    }
    for n in 0..30 {
        create!(Unit::factory() {
            name: format!("Pack {n:02}"),
            unit_category_id: UnitCategory::COUNT,
            factor: Decimal::from(n + 2),
        })
        .await?;
    }

    for (url, list, total) in [
        ("/alpha/categories?search=category&per_page=25", "categories", 30),
        ("/alpha/units?search=pack&per_page=25", "units", 30),
    ] {
        let response = app.get(url).acting_as(&s.alpha_user).header("host", "evil.test").await;
        let page = response.assert_ok().assert_inertia();
        let paged = page.prop(list).cloned().expect("a page");
        assert_eq!(paged["data"].as_array().map(Vec::len), Some(25), "{url}");
        assert_eq!(paged["total"], total, "{url}");
        assert_eq!(paged["last_page"], 2, "{url}");
        for link in link_urls(&paged) {
            assert!(
                link.starts_with(&format!("/alpha/{list}?")),
                "relative link, got {link}"
            );
            assert!(link.contains("per_page=25"), "{link} keeps per_page");
        }

        let second = props(&app, &s.alpha_user, &format!("{url}&page=2")).await;
        assert_eq!(rows(&second, list).len(), 5, "{url}");
    }

    Ok(())
}

// --- Group by -----------------------------------------------------------------------------

/// Tools (3), Hardware (2), Hardware / Fasteners (30) and 2 without a category, made out of
/// path order so the order can't come from the ids.
async fn tree(owner: &Company) -> laravel::Result<(Category, Category, Category)> {
    let tools = category("Tools", None).await?;
    let fasteners_parent = category("Hardware", None).await?;
    let fasteners = category("Fasteners", Some(&fasteners_parent)).await?;
    items(owner, "Tool", 3, Some(&tools)).await?;
    items(owner, "Fastener", 30, Some(&fasteners)).await?;
    items(owner, "Hardware", 2, Some(&fasteners_parent)).await?;
    items(owner, "Loose", 2, None).await?;
    Ok((tools, fasteners_parent, fasteners))
}

#[laravel::test]
async fn products_group_by_category_in_path_order_with_counts_across_pages(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let (tools, hardware, fasteners) = tree(&s.alpha).await?;
    let (t, h, f) = (tools.id.to_string(), hardware.id.to_string(), fasteners.id.to_string());

    let first = props(&app, &s.alpha_user, "/alpha/products?group_by=category&per_page=25").await;
    assert_eq!(first["products"]["total"], 37);
    assert_eq!(
        groups(&first),
        [
            (h.clone(), "Hardware".to_owned(), 2),
            (f.clone(), "Hardware / Fasteners".to_owned(), 30),
        ]
    );
    let page = rows(&first, "products");
    assert_eq!(field(page, "groupKey")[..3], [h.clone(), h.clone(), f.clone()]);
    assert_eq!(
        field(page, "sku")[..4],
        ["Hardware-00", "Hardware-01", "Fastener-00", "Fastener-01"]
    );

    // Fasteners run over to page 2: the header shows again, with the same count.
    let second = props(
        &app,
        &s.alpha_user,
        "/alpha/products?group_by=category&per_page=25&page=2",
    )
    .await;
    assert_eq!(
        groups(&second),
        [
            (f.clone(), "Hardware / Fasteners".to_owned(), 30),
            (t.clone(), "Tools".to_owned(), 3),
            ("none".to_owned(), "No category".to_owned(), 2),
        ]
    );
    let page = rows(&second, "products");
    assert_eq!(page.len(), 12);
    assert_eq!(field(page, "sku")[0], "Fastener-23");
    assert_eq!(field(page, "groupKey")[10..], ["none", "none"]);

    // Every group's count is its rows across all pages, and they add up to the total.
    let all = props(&app, &s.alpha_user, "/alpha/products?group_by=category&per_page=100").await;
    let mut counted = std::collections::HashMap::<String, i64>::new();
    for key in field(rows(&all, "products"), "groupKey") {
        *counted.entry(key).or_default() += 1;
    }
    let headers = groups(&all);
    assert_eq!(headers.len(), 4);
    for (key, _, count) in &headers {
        assert_eq!(counted.get(key), Some(count), "group {key}");
    }
    assert_eq!(headers.iter().map(|(_, _, count)| count).sum::<i64>(), 37);

    Ok(())
}

#[laravel::test]
async fn grouped_rows_keep_the_chosen_sort_inside_each_group(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let (_, hardware, _) = tree(&s.alpha).await?;
    let h = hardware.id.to_string();

    let page = props(
        &app,
        &s.alpha_user,
        "/alpha/products?group_by=category&sort=-name&per_page=25",
    )
    .await;
    let rows = rows(&page, "products");
    assert_eq!(field(rows, "groupKey")[..2], [h.clone(), h]);
    assert_eq!(field(rows, "sku")[..3], ["Hardware-01", "Hardware-00", "Fastener-29"]);

    Ok(())
}

#[laravel::test]
async fn grouping_keeps_the_search_and_filters(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let (tools, hardware, fasteners) = tree(&s.alpha).await?;
    create!(Product::factory().service() {
        name: "Tool repair",
        sku: "SRV-1",
        owner_company: &s.alpha,
        category_id: Some(tools.id),
    })
    .await?;

    // "fastener-1" matches Fastener-10 to 19, "-00" the first of each group.
    let searched = props(
        &app,
        &s.alpha_user,
        "/alpha/products?group_by=category&search=fastener-1",
    )
    .await;
    assert_eq!(searched["products"]["total"], 10);
    assert_eq!(
        groups(&searched),
        [(fasteners.id.to_string(), "Hardware / Fasteners".to_owned(), 10)]
    );
    let searched = props(&app, &s.alpha_user, "/alpha/products?group_by=category&search=-00").await;
    assert_eq!(searched["products"]["total"], 4);
    assert_eq!(
        groups(&searched),
        [
            (hardware.id.to_string(), "Hardware".to_owned(), 1),
            (fasteners.id.to_string(), "Hardware / Fasteners".to_owned(), 1),
            (tools.id.to_string(), "Tools".to_owned(), 1),
            ("none".to_owned(), "No category".to_owned(), 1),
        ]
    );

    let services = props(&app, &s.alpha_user, "/alpha/products?group_by=category&type=service").await;
    assert_eq!(groups(&services), [(tools.id.to_string(), "Tools".to_owned(), 1)]);

    let in_hardware = format!("/alpha/products?group_by=category&category={}", hardware.id);
    let in_hardware = props(&app, &s.alpha_user, &in_hardware).await;
    assert_eq!(
        groups(&in_hardware),
        [
            (hardware.id.to_string(), "Hardware".to_owned(), 2),
            (fasteners.id.to_string(), "Hardware / Fasteners".to_owned(), 30),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn products_group_by_type_stocked_first(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    for n in 0..3 {
        create!(Product::factory().service() {
            name: format!("Delivery {n}"),
            sku: format!("D-{n}"),
            owner_company: &s.alpha,
        })
        .await?;
    }
    items(&s.alpha, "Zinc", 2, None).await?;

    let page = props(&app, &s.alpha_user, "/alpha/products?group_by=type").await;
    assert_eq!(
        groups(&page),
        [
            ("stocked".to_owned(), "Stocked".to_owned(), 2),
            ("service".to_owned(), "Service".to_owned(), 3),
        ]
    );
    assert_eq!(
        field(rows(&page, "products"), "sku"),
        ["Zinc-00", "Zinc-01", "D-0", "D-1", "D-2"]
    );
    assert_eq!(
        field(rows(&page, "products"), "groupKey"),
        ["stocked", "stocked", "service", "service", "service"]
    );

    Ok(())
}

#[laravel::test]
async fn an_unknown_group_by_renders_the_list_ungrouped(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    tree(&s.alpha).await?;

    for url in [
        "/alpha/products?group_by=bogus",
        "/alpha/products",
        "/alpha/units?group_by=category",
    ] {
        let page = props(&app, &s.alpha_user, url).await;
        assert_eq!(page["groups"], json!([]), "{url}");
        assert_eq!(page["filters"]["group_by"], Value::Null, "{url}");
    }
    let page = props(&app, &s.alpha_user, "/alpha/products?group_by=bogus").await;
    assert_eq!(field(rows(&page, "products"), "sku")[0], "Fastener-00");
    for link in link_urls(&page["products"]) {
        assert!(!link.contains("group_by"), "dropped group_by, got {link}");
    }

    Ok(())
}

#[laravel::test]
async fn products_without_a_category_form_one_group(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let tools = category("Tools", None).await?;
    items(&s.alpha, "Loose", 3, None).await?;
    items(&s.alpha, "Hammer", 1, Some(&tools)).await?;
    items(&s.alpha, "Apple", 2, None).await?;

    let page = props(&app, &s.alpha_user, "/alpha/products?group_by=category").await;
    assert_eq!(
        groups(&page),
        [
            (tools.id.to_string(), "Tools".to_owned(), 1),
            ("none".to_owned(), "No category".to_owned(), 5),
        ]
    );
    assert_eq!(
        field(rows(&page, "products"), "sku"),
        ["Hammer-00", "Apple-00", "Apple-01", "Loose-00", "Loose-01", "Loose-02"]
    );

    Ok(())
}

#[laravel::test]
async fn alphas_hidden_products_count_only_in_betas_groups(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let (_, _, fasteners) = tree(&s.alpha).await?;
    let hidden = Product::query()
        .filter(Product::sku.eq("Fastener-05"))
        .first_or_fail()
        .await?;
    create!(CompanyProduct::factory().for_product(&hidden) { company_id: s.alpha.id, active: false }).await?;

    let count_in = |page: &Value| {
        groups(page)
            .into_iter()
            .find(|(key, _, _)| *key == fasteners.id.to_string())
            .map(|(_, _, count)| count)
    };
    let alpha = props(&app, &s.alpha_user, "/alpha/products?group_by=category&per_page=100").await;
    let beta = props(&app, &s.beta_user, "/beta/products?group_by=category&per_page=100").await;
    assert_eq!(count_in(&alpha), Some(29));
    assert_eq!(alpha["products"]["total"], 36);
    assert_eq!(count_in(&beta), Some(30));
    assert_eq!(beta["products"]["total"], 37);

    // Alpha's "Hidden here" filter groups the hidden one alone.
    let only_hidden = props(&app, &s.alpha_user, "/alpha/products?group_by=category&status=hidden").await;
    assert_eq!(count_in(&only_hidden), Some(1));
    assert_eq!(groups(&only_hidden).len(), 1);

    Ok(())
}

#[laravel::test]
async fn units_group_by_unit_category(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    for (name, category, factor) in [
        ("Box of 100", UnitCategory::COUNT, "100"),
        ("Box of 12", UnitCategory::COUNT, "12"),
        ("Sack 50 kg", UnitCategory::WEIGHT, "50"),
    ] {
        create!(Unit::factory() {
            name: name,
            unit_category_id: category,
            factor: factor.parse::<Decimal>().unwrap(),
        })
        .await?;
    }

    let page = props(&app, &s.alpha_user, "/alpha/units?group_by=unit_category").await;
    let count = UnitCategory::COUNT.to_string();
    let weight = UnitCategory::WEIGHT.to_string();
    assert_eq!(
        groups(&page),
        [
            (count.clone(), "Count".to_owned(), 3),
            (weight.clone(), "Weight".to_owned(), 2),
            (UnitCategory::VOLUME.to_string(), "Volume".to_owned(), 1),
            (UnitCategory::LENGTH.to_string(), "Length".to_owned(), 1),
        ]
    );
    assert_eq!(
        field(rows(&page, "units"), "groupKey")[..5],
        [count.clone(), count.clone(), count, weight.clone(), weight]
    );

    // Searching shrinks the counts, and only groups on the page get a header.
    let searched = props(&app, &s.alpha_user, "/alpha/units?group_by=unit_category&search=box").await;
    assert_eq!(
        groups(&searched),
        [(UnitCategory::COUNT.to_string(), "Count".to_owned(), 2)]
    );

    Ok(())
}

// --- Permissions and isolation ------------------------------------------------------------

#[laravel::test]
async fn grouped_lists_need_their_permission_and_stay_in_the_company(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    tree(&s.alpha).await?;
    let outsider = create!(User::factory() { name: "Olga Outsider", email: "olga@flux.test" }).await?;
    join(&s.alpha, &outsider).await?;

    for url in [
        "/alpha/products?group_by=category&per_page=25",
        "/alpha/units?group_by=unit_category",
        "/alpha/categories?per_page=25",
    ] {
        app.get(url).acting_as(&outsider).await.assert_forbidden();
    }
    put_in_groups(&s.alpha, &outsider, &["inventory_user"]).await?;
    app.get("/alpha/products?group_by=category&per_page=25")
        .acting_as(&outsider)
        .await
        .assert_ok();

    for url in [
        "/beta/products?group_by=category&per_page=25",
        "/beta/units?group_by=unit_category",
        "/beta/categories?per_page=25",
    ] {
        assert_cannot_reach(&app, &s.alpha_user, url).await;
    }

    Ok(())
}

// --- Tester: Group by with every sort, counts across pages, crafted params -----------------

/// Sets the shared sale price (in the owner's currency) of the product with this SKU.
async fn shared_price(sku: &str, price: &str, currency: &str) -> laravel::Result<()> {
    let mut product = Product::query().filter(Product::sku.eq(sku)).first_or_fail().await?;
    let price = price.parse::<Decimal>().unwrap();
    app::audit::transaction(async || {
        laravel::model::update!(product {
            sale_price: Some(price.clone()),
            price_currency: Some(currency)
        })
        .await?;
        Ok(())
    })
    .await
}

/// Walks every page of `url` (which must not carry `page`) and checks the Group by contract:
/// each page's headers are its runs of `groupKey` in order, a group's header carries the same
/// count on every page, each count equals the group's rows across all pages, the counts add up
/// to the total, and a group never comes back after another one started. Returns every row in
/// list order.
async fn walk_grouped(app: &Application, user: &User, url: &str) -> Vec<Value> {
    let mut all = Vec::new();
    let mut seen: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut page_number = 1;
    let total = loop {
        let page = props(app, user, &format!("{url}&page={page_number}")).await;
        let page_rows = rows(&page, "products").to_vec();
        let mut runs: Vec<String> = field(&page_rows, "groupKey");
        runs.dedup();
        let headers = groups(&page);
        assert_eq!(
            headers.iter().map(|(key, _, _)| key.clone()).collect::<Vec<_>>(),
            runs,
            "{url} page {page_number}: one header per run of rows, in order"
        );
        for (key, _, count) in headers {
            if let Some(before) = seen.insert(key.clone(), count) {
                assert_eq!(before, count, "{url}: {key} keeps its count across pages");
            }
            if order.last() != Some(&key) {
                assert!(
                    !order.contains(&key),
                    "{url}: group {key} comes back after another started"
                );
                order.push(key);
            }
        }
        all.extend(page_rows);
        let last_page = page["products"]["last_page"].as_i64().unwrap_or(1);
        if page_number >= last_page {
            break page["products"]["total"].as_i64().unwrap_or(-1);
        }
        page_number += 1;
    };

    let mut counted: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for key in field(&all, "groupKey") {
        *counted.entry(key).or_default() += 1;
    }
    assert_eq!(counted, seen, "{url}: each header counts its rows across pages");
    assert_eq!(seen.values().sum::<i64>(), total, "{url}: counts add up to the total");
    assert_eq!(all.len() as i64, total, "{url}: every row on exactly one page");
    all
}

#[laravel::test]
async fn group_by_works_with_every_sort_including_price(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let (tools, _, _) = tree(&s.alpha).await?;
    for n in 0..3 {
        create!(Product::factory().service() {
            name: format!("Service {n}"),
            sku: format!("SRV-{n}"),
            owner_company: &s.alpha,
            category_id: (n != 2).then_some(tools.id),
        })
        .await?;
    }
    // Shared prices on some products, one in another currency (no price here), one priced only
    // in Alpha's own settings.
    for (sku, price) in [
        ("Fastener-03", "5.00"),
        ("Fastener-07", "1.50"),
        ("Fastener-29", "9.99"),
        ("Tool-01", "100"),
        ("Loose-00", "0"),
        ("SRV-1", "75.25"),
    ] {
        shared_price(sku, price, "PHP").await?;
    }
    shared_price("Tool-02", "3.00", "USD").await?;
    let tool_00 = Product::query()
        .filter(Product::sku.eq("Tool-00"))
        .first_or_fail()
        .await?;
    support::set_price_here(&app, &s.alpha_user, "alpha", &tool_00, json!("42.00")).await;

    let price_of = |row: &Value| row["salePrice"].as_str().map(|price| price.parse::<Decimal>().unwrap());
    for group_by in ["category", "type"] {
        for sort in ["", "name", "-name", "sku", "-sku", "price", "-price"] {
            let url = format!("/alpha/products?group_by={group_by}&sort={sort}&per_page=25");
            let all = walk_grouped(&app, &s.alpha_user, &url).await;
            assert_eq!(all.len(), 40, "{url}");

            // Inside each group, the rows follow the sort.
            let mut start = 0;
            while start < all.len() {
                let key = all[start]["groupKey"].clone();
                let end = start + all[start..].iter().take_while(|row| row["groupKey"] == key).count();
                let group = &all[start..end];
                for pair in group.windows(2) {
                    let (a, b) = (&pair[0], &pair[1]);
                    let (an, bn) = (a["name"].as_str().unwrap(), b["name"].as_str().unwrap());
                    let (asku, bsku) = (a["sku"].as_str().unwrap(), b["sku"].as_str().unwrap());
                    let ok = match sort {
                        "" | "name" => an <= bn,
                        "-name" => an >= bn,
                        "sku" => asku <= bsku,
                        "-sku" => asku >= bsku,
                        // Products without a price here come last either way.
                        "price" => match (price_of(a), price_of(b)) {
                            (Some(x), Some(y)) => x <= y,
                            (Some(_), None) | (None, None) => true,
                            (None, Some(_)) => false,
                        },
                        "-price" => match (price_of(a), price_of(b)) {
                            (Some(x), Some(y)) => x >= y,
                            (Some(_), None) | (None, None) => true,
                            (None, Some(_)) => false,
                        },
                        _ => unreachable!(),
                    };
                    assert!(ok, "{url}: {asku} before {bsku} in group {key}");
                }
                start = end;
            }
        }
    }

    // The price sort inside Tools: Alpha's own price, then the shared one; the USD price isn't
    // used here so Tool-02 sorts with the unpriced.
    let page = props(
        &app,
        &s.alpha_user,
        "/alpha/products?group_by=category&sort=price&per_page=100",
    )
    .await;
    let tools_key = tools.id.to_string();
    let tools_rows: Vec<String> = rows(&page, "products")
        .iter()
        .filter(|row| row["groupKey"].as_str() == Some(tools_key.as_str()))
        .map(|row| row["sku"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(tools_rows, ["Tool-00", "SRV-1", "Tool-01", "SRV-0", "Tool-02"]);

    Ok(())
}

#[laravel::test]
async fn grouped_counts_hold_on_every_page_with_filters_and_hidden_products(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    tree(&s.alpha).await?;
    let hidden = Product::query()
        .filter(Product::sku.eq("Fastener-11"))
        .first_or_fail()
        .await?;
    create!(CompanyProduct::factory().for_product(&hidden) { company_id: s.alpha.id, active: false }).await?;
    let hidden_in_beta = Product::query()
        .filter(Product::sku.eq("Tool-00"))
        .first_or_fail()
        .await?;
    create!(CompanyProduct::factory().for_product(&hidden_in_beta) { company_id: s.beta.id, active: false }).await?;

    for (user, url, total) in [
        (&s.alpha_user, "/alpha/products?group_by=category&per_page=25", 36),
        (&s.beta_user, "/beta/products?group_by=category&per_page=25", 36),
        (&s.alpha_user, "/alpha/products?group_by=type&per_page=25", 36),
        (
            &s.alpha_user,
            "/alpha/products?group_by=category&per_page=25&search=1",
            14,
        ),
        (
            &s.alpha_user,
            "/alpha/products?group_by=category&per_page=25&status=all",
            37,
        ),
        (
            &s.alpha_user,
            "/alpha/products?group_by=category&per_page=25&status=hidden",
            1,
        ),
        (
            &s.beta_user,
            "/beta/products?group_by=category&per_page=25&status=hidden",
            1,
        ),
        (
            &s.alpha_user,
            "/alpha/products?group_by=category&per_page=25&search=nothing-matches",
            0,
        ),
    ] {
        let all = walk_grouped(&app, user, url).await;
        assert_eq!(all.len(), total, "{url}");
    }

    // Each company's hidden product is the one in its own "Hidden here" group.
    let alpha = props(&app, &s.alpha_user, "/alpha/products?group_by=category&status=hidden").await;
    assert_eq!(field(rows(&alpha, "products"), "sku"), ["Fastener-11"]);
    let beta = props(&app, &s.beta_user, "/beta/products?group_by=category&status=hidden").await;
    assert_eq!(field(rows(&beta, "products"), "sku"), ["Tool-00"]);

    Ok(())
}

#[laravel::test]
async fn a_grouped_page_past_the_end_has_no_rows_or_headers_and_the_real_total(
    app: Application,
) -> laravel::Result<()> {
    let s = managers().await?;
    tree(&s.alpha).await?;

    let past = props(
        &app,
        &s.alpha_user,
        "/alpha/products?group_by=category&per_page=25&page=5",
    )
    .await;
    assert!(rows(&past, "products").is_empty());
    assert_eq!(past["groups"], json!([]));
    assert_eq!(past["products"]["total"], 37);
    assert_eq!(past["products"]["last_page"], 2);

    // The last page: the rest, and no Next.
    let last = props(
        &app,
        &s.alpha_user,
        "/alpha/products?group_by=category&per_page=25&page=2",
    )
    .await;
    assert_eq!(rows(&last, "products").len(), 12);
    assert_eq!(last["products"]["next_page_url"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn crafted_list_params_render_the_page_with_safe_defaults(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    tree(&s.alpha).await?;

    for url in [
        "/alpha/products?per_page=1000000",
        "/alpha/products?per_page=-1",
        "/alpha/products?per_page=0",
        "/alpha/products?per_page=18446744073709551616",
        "/alpha/products?per_page[]=100",
        "/alpha/products?per_page=100&per_page=1000000",
        "/alpha/products?page=-1",
        "/alpha/products?page=0",
        "/alpha/products?page=abc",
        "/alpha/products?page[]=2",
        "/alpha/products?group_by=category%27%3B%20drop%20table%20products%3B--",
        "/alpha/products?group_by=category%20desc",
        "/alpha/products?group_by[]=category",
        "/alpha/products?group_by=CATEGORY",
        "/alpha/products?sort=price%3B%20drop%20table%20products",
        "/alpha/products?category=-1&type=bogus&status[]=all",
        "/alpha/products?category=99999999999999999999",
        "/alpha/products?search=%E2%9C%93%F0%9F%94%A9",
        "/alpha/products?search=%00",
        "/alpha/categories?per_page=1000000&page=-3",
        "/alpha/units?per_page=1000000&group_by=unit_category%27--&page=-3",
        "/alpha/units?group_by[]=unit_category",
    ] {
        let response = app.get(url).acting_as(&s.alpha_user).await;
        assert_eq!(response.status().as_u16(), 200, "{url}");
    }

    // A huge or refused size gives 50 rows, never all of them; refused grouping gives none.
    for url in [
        "/alpha/products?per_page=1000000",
        "/alpha/products?per_page[]=100",
        "/alpha/products?group_by=category%27%3B%20drop%20table%20products%3B--",
        "/alpha/products?group_by[]=category",
    ] {
        let page = props(&app, &s.alpha_user, url).await;
        assert_eq!(page["products"]["per_page"], 50, "{url}");
        assert_eq!(page["groups"], json!([]), "{url}");
        assert_eq!(page["filters"]["group_by"], Value::Null, "{url}");
    }
    // The table is still there.
    assert_eq!(Product::query().count().await?, 37);

    Ok(())
}

#[laravel::test]
async fn huge_page_numbers_render_an_empty_page_not_an_error(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    tree(&s.alpha).await?;

    for url in [
        "/alpha/products?page=9223372036854775807",
        "/alpha/products?page=9223372036854775808",
        "/alpha/products?page=18446744073709551615",
        "/alpha/products?page=99999999999999999999",
        "/alpha/products?page=184467440737095517&group_by=category",
        "/alpha/categories?page=9223372036854775807",
        "/alpha/units?page=18446744073709551615&group_by=unit_category",
    ] {
        let response = app.get(url).acting_as(&s.alpha_user).await;
        assert_eq!(response.status().as_u16(), 200, "{url}");
    }

    Ok(())
}

#[laravel::test]
async fn product_search_on_the_list_ignores_case_in_unicode_and_matches_wildcards_literally(
    app: Application,
) -> laravel::Result<()> {
    let s = managers().await?;
    item(&s.alpha, "Ñandú tuerca", "NAN-1", None).await?;
    item(&s.alpha, "Bolt_A", "UND-1", None).await?;
    item(&s.alpha, "BoltXA", "UND-2", None).await?;
    item(&s.alpha, "Tag 50%", "PCT-1", None).await?;
    item(&s.alpha, "Tag 500", "PCT-2", None).await?;

    for (search, expected) in [
        ("%C3%B1and%C3%BA", vec!["NAN-1"]),
        ("t_a", vec!["UND-1"]),
        ("50%25", vec!["PCT-1"]),
    ] {
        let page = props(
            &app,
            &s.alpha_user,
            &format!("/alpha/products?search={search}&group_by=category"),
        )
        .await;
        assert_eq!(field(rows(&page, "products"), "sku"), expected, "{search}");
        assert_eq!(
            groups(&page),
            [("none".to_owned(), "No category".to_owned(), expected.len() as i64)],
            "{search}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn betas_grouped_lists_show_betas_settings_and_alpha_cannot_open_them(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let (_, _, fasteners) = tree(&s.alpha).await?;
    // Beta hides three fasteners; Alpha still counts all 30.
    for sku in ["Fastener-00", "Fastener-01", "Fastener-02"] {
        let product = Product::query().filter(Product::sku.eq(sku)).first_or_fail().await?;
        create!(CompanyProduct::factory().for_product(&product) { company_id: s.beta.id, active: false }).await?;
    }
    let count_in = |page: &Value| {
        groups(page)
            .into_iter()
            .find(|(key, _, _)| *key == fasteners.id.to_string())
            .map(|(_, _, count)| count)
    };
    let alpha = props(&app, &s.alpha_user, "/alpha/products?group_by=category&per_page=100").await;
    let beta = props(&app, &s.beta_user, "/beta/products?group_by=category&per_page=100").await;
    assert_eq!(count_in(&alpha), Some(30));
    assert_eq!(count_in(&beta), Some(27));

    for url in [
        "/beta/products?group_by=type&per_page=25",
        "/beta/products?per_page=100&page=2",
        "/beta/units?per_page=25",
        "/beta/categories?search=a",
    ] {
        assert_cannot_reach(&app, &s.alpha_user, url).await;
    }

    Ok(())
}
