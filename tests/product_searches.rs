mod support;

use app::models::{CompanyProduct, Product, User};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use support::{TwoCompanies, assert_cannot_reach, join, product, put_in_groups, two_companies};

/// Both members can view products in their own company.
async fn viewers() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_user"]).await?;
    Ok(s)
}

/// The search as `user` sees it, asking for JSON like the picker and ⌘K do.
async fn search(app: &Application, user: &User, code: &str, q: &str) -> Vec<Value> {
    let response = app
        .get(format!("/{code}/products/search?q={}", encode(q)))
        .acting_as(user)
        .header("accept", "application/json")
        .await;
    response.assert_ok();
    response.json().as_array().cloned().expect("a list of options")
}

async fn found(app: &Application, user: &User, code: &str, q: &str) -> Vec<String> {
    search(app, user, code, q)
        .await
        .iter()
        .map(|option| option["description"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn encode(q: &str) -> String {
    q.replace('%', "%25").replace(' ', "%20").replace('&', "%26")
}

async fn with_barcode(product: Product, barcode: &str) -> laravel::Result<Product> {
    let mut product = product;
    app::audit::transaction(async || {
        update!(product { barcode: Some(barcode) }).await?;
        Ok(())
    })
    .await?;
    Ok(product)
}

#[laravel::test]
async fn a_product_is_found_by_part_of_its_name_its_sku_and_its_exact_barcode(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let bolt = with_barcode(bolt, "4800001234567").await?;
    product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    product(&s.alpha, "Washer M8", "WS-M8").await?;

    assert_eq!(found(&app, &s.alpha_user, "alpha", "bolt").await, ["HB-M8"]);
    assert_eq!(found(&app, &s.alpha_user, "alpha", "BOLT m8").await, ["HB-M8"]);
    assert_eq!(found(&app, &s.alpha_user, "alpha", "hn-m8").await, ["HN-M8"]);
    assert_eq!(found(&app, &s.alpha_user, "alpha", "4800001234567").await, ["HB-M8"]);
    assert_eq!(found(&app, &s.alpha_user, "alpha", "hex").await, ["HB-M8", "HN-M8"]);

    // The options the picker reads: the id, the name, and the SKU as the second line.
    assert_eq!(
        search(&app, &s.alpha_user, "alpha", "4800001234567").await,
        [json!({ "value": bolt.id, "label": "Hex bolt M8", "description": "HB-M8" })]
    );

    // Products are shared: Beta finds Alpha's product too.
    assert_eq!(found(&app, &s.beta_user, "beta", "bolt").await, ["HB-M8"]);

    Ok(())
}

#[laravel::test]
async fn like_wildcards_in_the_term_match_only_themselves(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    product(&s.alpha, "Discount 50% tag", "TAG-50").await?;

    assert_eq!(found(&app, &s.alpha_user, "alpha", "%").await, ["TAG-50"]);
    assert!(found(&app, &s.alpha_user, "alpha", "_x_").await.is_empty());
    assert!(found(&app, &s.alpha_user, "alpha", "' or 1=1 --").await.is_empty());

    Ok(())
}

#[laravel::test]
async fn archived_products_and_products_hidden_here_are_not_found(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    let mut archived = product(&s.alpha, "Hex bolt Old", "HB-OLD").await?;
    let hidden = product(&s.alpha, "Hex bolt Hidden", "HB-HID").await?;
    product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    app::audit::transaction(async || {
        update!(archived { active: false }).await?;
        create!(CompanyProduct::factory().for_product(&hidden) { company_id: s.alpha.id, active: false }).await?;
        Ok(())
    })
    .await?;

    assert_eq!(found(&app, &s.alpha_user, "alpha", "hex bolt").await, ["HB-M8"]);
    assert!(found(&app, &s.alpha_user, "alpha", "HB-OLD").await.is_empty());
    assert!(found(&app, &s.alpha_user, "alpha", "HB-HID").await.is_empty());
    assert_eq!(found(&app, &s.alpha_user, "alpha", "").await, ["HB-M8"]);

    // Hidden in Alpha only: Beta still finds it.
    assert_eq!(found(&app, &s.beta_user, "beta", "hex bolt").await, ["HB-HID", "HB-M8"]);

    Ok(())
}

#[laravel::test]
async fn at_most_20_results_and_an_empty_q_gives_the_first_20_by_name(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    for n in (1..=25).rev() {
        product(&s.alpha, &format!("Bolt {n:02}"), &format!("B-{n:02}")).await?;
    }
    product(&s.alpha, "Anchor", "ANC").await?;

    let bolts = found(&app, &s.alpha_user, "alpha", "bolt").await;
    assert_eq!(bolts.len(), 20);
    assert_eq!(bolts.first().map(String::as_str), Some("B-01"));
    assert_eq!(bolts.last().map(String::as_str), Some("B-20"));

    let first = found(&app, &s.alpha_user, "alpha", "").await;
    let expected: Vec<String> = ["ANC".to_owned()]
        .into_iter()
        .chain((1..=19).map(|n| format!("B-{n:02}")))
        .collect();
    assert_eq!(first, expected);

    // No `q` at all is the same as an empty one.
    app.get("/alpha/products/search")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_json_count(20)
        .assert_json_path("0.description", "ANC");

    Ok(())
}

#[laravel::test]
async fn an_exact_sku_comes_first_even_when_other_names_contain_it(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    product(&s.alpha, "Adapter for M8 bolts", "AD-1").await?;
    product(&s.alpha, "Bracket M8", "BR-1").await?;
    product(&s.alpha, "Zinc screw", "m8").await?;
    let scanned = product(&s.alpha, "Washer", "WS-1").await?;
    with_barcode(scanned, "M8").await?;

    // Exact SKU (any letter case) or exact barcode first, then by name.
    assert_eq!(
        found(&app, &s.alpha_user, "alpha", "M8").await,
        ["WS-1", "m8", "AD-1", "BR-1"]
    );

    Ok(())
}

#[laravel::test]
async fn searching_needs_products_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.get("/alpha/products/search?q=bolt")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    put_in_groups(&s.alpha, &s.alpha_user, &["sales_own"]).await?;
    assert_eq!(found(&app, &s.alpha_user, "alpha", "bolt").await, ["HB-M8"]);

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_cannot_search_in_beta(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    product(&s.beta, "Hex bolt M8", "HB-M8").await?;

    assert_cannot_reach(&app, &s.alpha_user, "/beta/products/search?q=bolt").await;
    app.get("/beta/products/search?q=bolt")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    // A member of Beta without access there is refused too, though Alpha lets them search.
    let both = create!(User::factory() { name: "Bo Both", email: "bo@both.test" }).await?;
    join(&s.alpha, &both).await?;
    join(&s.beta, &both).await?;
    put_in_groups(&s.alpha, &both, &["inventory_user"]).await?;
    assert_eq!(found(&app, &both, "alpha", "bolt").await, ["HB-M8"]);
    app.get("/beta/products/search?q=bolt")
        .acting_as(&both)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn a_signed_out_json_request_gets_401_and_is_not_where_login_lands(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;

    let login_page = app.get("/login").await;
    let search = app
        .get("/alpha/products/search?q=bolt")
        .with_cookies_from(&login_page)
        .header("accept", "application/json")
        .await;
    search.assert_unauthorized();

    app.post("/login")
        .with_cookies_from(&login_page)
        .with_cookies_from(&search)
        .form([("email", "mia@member.test"), ("password", "password")])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&s.alpha_user);

    Ok(())
}

// --- Tester: wildcards, long and odd terms, super admin, isolation --------------------------

async fn search_status(app: &Application, user: &User, url: &str) -> u16 {
    app.get(url)
        .acting_as(user)
        .header("accept", "application/json")
        .await
        .status()
        .as_u16()
}

#[laravel::test]
async fn an_underscore_and_a_percent_match_only_themselves(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    product(&s.alpha, "Bolt_A", "UND-1").await?;
    product(&s.alpha, "BoltXA", "UND-2").await?;
    product(&s.alpha, "Tag 50%", "PCT-1").await?;
    product(&s.alpha, "Tag 500", "PCT-2").await?;
    product(&s.alpha, "Back\\slash", "BSL-1").await?;

    assert_eq!(found(&app, &s.alpha_user, "alpha", "t_a").await, ["UND-1"]);
    assert_eq!(found(&app, &s.alpha_user, "alpha", "_").await, ["UND-1"]);
    assert_eq!(found(&app, &s.alpha_user, "alpha", "50%").await, ["PCT-1"]);
    assert_eq!(found(&app, &s.alpha_user, "alpha", "k\\s").await, ["BSL-1"]);

    Ok(())
}

#[laravel::test]
async fn unicode_terms_ignore_case(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    product(&s.alpha, "Ñandú tuerca", "ÑAN-1").await?;
    product(&s.alpha, "Bolt", "B-1").await?;

    assert_eq!(found(&app, &s.alpha_user, "alpha", "ñandú").await, ["ÑAN-1"]);
    // An exact SKU in another letter case comes first, accents and all.
    assert_eq!(found(&app, &s.alpha_user, "alpha", "ñan-1").await, ["ÑAN-1"]);
    assert!(found(&app, &s.alpha_user, "alpha", "🔩").await.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_term_of_100_characters_searches_and_a_longer_one_is_not_an_error(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    let long_name = "x".repeat(100);
    product(&s.alpha, &long_name, "LONG-1").await?;
    product(&s.alpha, "Anchor", "ANC").await?;

    assert_eq!(found(&app, &s.alpha_user, "alpha", &long_name).await, ["LONG-1"]);

    for q in ["x".repeat(101), "y".repeat(10_000)] {
        let status = search_status(&app, &s.alpha_user, &format!("/alpha/products/search?q={q}")).await;
        assert!(
            status == 200 || status == 422,
            "q of {} characters gave {status}",
            q.len()
        );
    }

    Ok(())
}

/// A term over 100 characters is cut to its first 100, never dropped: no term at all would answer
/// a search nobody typed with the first 20 products.
#[laravel::test]
async fn a_term_over_100_characters_does_not_list_unrelated_products(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    product(&s.alpha, "Anchor", "ANC").await?;
    product(&s.alpha, &"x".repeat(100), "LONG-1").await?;

    assert!(found(&app, &s.alpha_user, "alpha", &"z".repeat(101)).await.is_empty());
    assert!(
        found(&app, &s.alpha_user, "alpha", &"z".repeat(10_000))
            .await
            .is_empty()
    );
    // Cut by characters, not bytes, so a multi-byte letter at the cut is not an error.
    assert!(found(&app, &s.alpha_user, "alpha", &"ñ".repeat(150)).await.is_empty());
    assert_eq!(
        found(&app, &s.alpha_user, "alpha", &format!("{}yyy", "x".repeat(100))).await,
        ["LONG-1"]
    );

    Ok(())
}

#[laravel::test]
async fn search_results_are_never_cached(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    product(&s.alpha, "Bolt", "B-1").await?;

    app.get("/alpha/products/search?q=bolt")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_header("cache-control", "private, no-store");

    Ok(())
}

#[laravel::test]
async fn odd_query_params_are_not_errors(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    product(&s.alpha, "Bolt", "B-1").await?;

    for url in [
        "/alpha/products/search?q[]=bolt",
        "/alpha/products/search?q=bolt&q=nut",
        "/alpha/products/search?q=%00",
        "/alpha/products/search?q=%27%3B%20drop%20table%20products%3B--",
        "/alpha/products/search?q=bolt&limit=1000&per_page=1000",
    ] {
        assert_eq!(search_status(&app, &s.alpha_user, url).await, 200, "{url}");
    }
    // Extra params can't raise the limit.
    for n in 0..25 {
        product(&s.alpha, &format!("Nut {n:02}"), &format!("N-{n:02}")).await?;
    }
    app.get("/alpha/products/search?q=nut&limit=1000&per_page=1000")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_json_count(20);
    assert_eq!(Product::query().count().await?, 26);

    Ok(())
}

#[laravel::test]
async fn options_carry_only_the_id_name_and_sku(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    let bolt = product(&s.alpha, "Bolt", "B-1").await?;
    create!(CompanyProduct::factory().for_product(&bolt) { company_id: s.alpha.id, active: true }).await?;

    let options = search(&app, &s.alpha_user, "alpha", "bolt").await;
    assert_eq!(
        options,
        [json!({ "value": bolt.id, "label": "Bolt", "description": "B-1" })]
    );

    Ok(())
}

#[laravel::test]
async fn a_super_admin_searches_any_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    product(&s.beta, "Bolt", "B-1").await?;
    let root = create!(User::factory() { name: "Root", is_super_admin: true }).await?;

    assert_eq!(found(&app, &root, "beta", "bolt").await, ["B-1"]);
    assert_eq!(found(&app, &root, "alpha", "bolt").await, ["B-1"]);

    Ok(())
}

#[laravel::test]
async fn each_company_finds_what_is_hidden_only_in_the_other(app: Application) -> laravel::Result<()> {
    let s = viewers().await?;
    let hidden_in_beta = product(&s.alpha, "Hex bolt Beta-hidden", "HB-B").await?;
    let hidden_in_alpha = product(&s.beta, "Hex bolt Alpha-hidden", "HB-A").await?;
    create!(CompanyProduct::factory().for_product(&hidden_in_beta) { company_id: s.beta.id, active: false }).await?;
    create!(CompanyProduct::factory().for_product(&hidden_in_alpha) { company_id: s.alpha.id, active: false }).await?;

    assert_eq!(found(&app, &s.alpha_user, "alpha", "hex bolt").await, ["HB-B"]);
    assert_eq!(found(&app, &s.beta_user, "beta", "hex bolt").await, ["HB-A"]);
    assert_eq!(found(&app, &s.alpha_user, "alpha", "").await, ["HB-B"]);
    assert_eq!(found(&app, &s.beta_user, "beta", "").await, ["HB-A"]);

    // A company Alpha's member doesn't belong to, and an unknown company code.
    for url in ["/beta/products/search?q=", "/nope/products/search?q=bolt"] {
        let status = search_status(&app, &s.alpha_user, url).await;
        assert!(status == 403 || status == 404, "{url} gave {status}");
    }

    Ok(())
}

#[laravel::test]
async fn a_signed_out_request_without_json_is_sent_to_login(app: Application) -> laravel::Result<()> {
    viewers().await?;

    let response = app.get("/alpha/products/search?q=bolt").await;
    let status = response.status().as_u16();
    assert!(status == 401 || status == 302, "got {status}");

    Ok(())
}
