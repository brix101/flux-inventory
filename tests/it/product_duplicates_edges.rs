//! Duplicate product, edge cases: archived and hidden sources, another company's own settings,
//! odd `from` values, long multibyte names, one user per permission case and isolation.

use crate::support::{TwoCompanies, join, put_in_groups, set_price_here, two_companies, use_currency};
use app::models::{AuditLog, Category, Company, Product, Unit, UnitCategory, User};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn managers() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager"]).await?;
    Ok(s)
}

/// Flour owned by `owner`, sold at a shared 50.00 PHP, kept in kg and bought by the sack.
async fn flour(owner: &Company) -> laravel::Result<Product> {
    let baking = create!(Category::factory() { name: "Baking" }).await?;
    let sack = create!(Unit::factory() {
        unit_category_id: UnitCategory::WEIGHT,
        name: "Sack of 50 kg",
        factor: Decimal::from(50),
    })
    .await?;
    create!(Product::factory() {
        name: "Bread flour",
        sku: "FLOUR-B",
        barcode: Some("4800000000024"),
        owner_company: owner,
        category_id: Some(baking.id),
        unit_category_id: UnitCategory::WEIGHT,
        stock_unit_id: Unit::KG,
        purchase_unit_id: sack.id,
        description: Some("High protein."),
        price_currency: Some("PHP"),
        sale_price: Some("50".parse::<Decimal>()?),
    })
    .await
}

fn copy_url(company: &str, product: &Product) -> String {
    format!("/{company}/products/create?from={}", product.id)
}

/// The `copy` prop the new-product form gets for `url`.
async fn copy_of(app: &Application, user: &User, url: &str) -> Value {
    let mut copy = Value::Null;
    app.get(url)
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("copy", |value: Value| {
            copy = value;
            true
        });
    copy
}

/// The form React posts for Create, built from the copy plus the fields the user fills in (no
/// SKU: a new product gets the next automatic one).
fn create_form(copy: &Value) -> Value {
    json!({
        "name": copy["name"],
        "barcode": null,
        "category_id": copy["categoryId"],
        "product_type": copy["type"],
        "unit_category_id": copy["unitCategoryId"],
        "stock_unit_id": copy["stockUnitId"],
        "purchase_unit_id": copy["purchaseUnitId"],
        "description": copy["description"],
        "sale_price": copy["salePrice"],
    })
}

#[laravel::test]
async fn an_archived_product_can_still_be_duplicated(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let mut flour = flour(&s.alpha).await?;
    app::audit::transaction(async || {
        update!(flour { active: false }).await?;
        Ok(())
    })
    .await?;

    let copy = copy_of(&app, &s.alpha_user, &copy_url("alpha", &flour)).await;
    assert_eq!(copy["name"], "Bread flour (copy)");
    assert!(copy.get("active").is_none(), "the archived flag isn't copied");

    // The copy is created active.
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(create_form(&copy))
        .await
        .assert_redirect();
    let created = Product::query()
        .filter(Product::name.eq(copy["name"].as_str().expect("a name")))
        .first_or_fail()
        .await?;
    assert!(created.active);

    Ok(())
}

#[laravel::test]
async fn a_product_hidden_here_can_be_duplicated_and_the_copy_is_shown_here(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let flour = flour(&s.beta).await?;
    app.post(format!("/alpha/products/{}/company-archive", flour.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_redirect();

    let copy = copy_of(&app, &s.alpha_user, &copy_url("alpha", &flour)).await;
    assert_eq!(copy["name"], "Bread flour (copy)");
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(create_form(&copy))
        .await
        .assert_redirect();

    let created = Product::query()
        .filter(Product::name.eq(copy["name"].as_str().expect("a name")))
        .first_or_fail()
        .await?;
    app.get(format!("/alpha/products/{}", created.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("settings.active", true);

    Ok(())
}

#[laravel::test]
async fn the_shared_price_is_copied_not_either_companys_own_price(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let flour = flour(&s.beta).await?;
    // Beta and Alpha both have their own price, cost, reorder level and purchase unit.
    for (user, code, price) in [(&s.beta_user, "beta", "75"), (&s.alpha_user, "alpha", "80")] {
        app.put(format!("/{code}/products/{}/settings", flour.id))
            .acting_as(user)
            .json(json!({
                "average_cost": "40",
                "sale_price": price,
                "reorder_level": "100",
                "purchase_unit_id": Unit::KG,
            }))
            .await
            .assert_redirect();
    }

    let copy = copy_of(&app, &s.alpha_user, &copy_url("alpha", &flour)).await;
    assert_eq!(
        copy["salePrice"], "50.0000",
        "the shared price, not 75 (Beta's) nor 80 (Alpha's)"
    );
    assert_eq!(
        copy["purchaseUnitId"], flour.purchase_unit_id,
        "the shared purchase unit, not kg"
    );
    assert_eq!(copy["stockUnitId"], Unit::KG);
    let keys: Vec<&String> = copy.as_object().expect("an object").keys().collect();
    assert_eq!(
        keys.len(),
        8,
        "only the eight copied fields, never cost, reorder level or settings: {keys:?}"
    );

    Ok(())
}

#[laravel::test]
async fn a_price_only_set_here_is_not_copied(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let plain = create!(Product::factory() {
        name: "Plain bolt",
        sku: "BOLT-P",
        owner_company: &s.alpha,
        price_currency: None::<String>,
        sale_price: None::<Decimal>,
    })
    .await?;
    set_price_here(&app, &s.alpha_user, "alpha", &plain, json!("12.5")).await;

    // A price set only for this company is its own setting, never copied.
    let copy = copy_of(&app, &s.alpha_user, &copy_url("alpha", &plain)).await;
    assert_eq!(copy["salePrice"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn a_multibyte_name_cut_for_the_copy_can_be_created_as_it_is(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    // 255 characters of 3-byte CJK, with a space where the cut for " (copy)" falls.
    let name = format!("{} {}", "米".repeat(247), "粉".repeat(7));
    assert_eq!(name.chars().count(), 255);
    let long = create!(Product::factory() { name: &name, sku: "LONG-CJK", owner_company: &s.alpha }).await?;

    let copy = copy_of(&app, &s.alpha_user, &copy_url("alpha", &long)).await;
    let copied = copy["name"].as_str().expect("a name").to_owned();
    // Cut at 248 characters leaves "米"×247 + " ", whose trailing space is trimmed.
    assert_eq!(copied, format!("{} (copy)", "米".repeat(247)));
    assert!(copied.chars().count() <= 255);

    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(create_form(&copy))
        .await
        .assert_redirect();
    let created = Product::query()
        .filter(Product::name.eq(copy["name"].as_str().expect("a name")))
        .first_or_fail()
        .await?;
    assert_eq!(created.name, copied);

    // A copy of the copy adds " (copy)" again and still fits.
    let again = copy_of(&app, &s.alpha_user, &copy_url("alpha", &created)).await;
    assert!(again["name"].as_str().expect("a name").chars().count() <= 255);
    assert!(again["name"].as_str().expect("a name").ends_with(" (copy)"));

    Ok(())
}

#[laravel::test]
async fn odd_from_values_give_a_blank_form_or_not_found(app: Application) -> laravel::Result<()> {
    let s = managers().await?;

    for url in [
        "/alpha/products/create?from=-1",
        "/alpha/products/create?from=0",
        "/alpha/products/create?from=9223372036854775807",
    ] {
        let response = app.get(url).acting_as(&s.alpha_user).await;
        assert_eq!(response.status().as_u16(), 404, "{url}");
    }
    for url in [
        "/alpha/products/create?from=",
        "/alpha/products/create?from=99999999999999999999999",
        "/alpha/products/create?from=1.5",
        "/alpha/products/create?from=1%20OR%201=1",
    ] {
        let response = app.get(url).acting_as(&s.alpha_user).await;
        assert_eq!(response.status().as_u16(), 200, "{url}");
        response.assert_inertia().equals("copy", Value::Null);
    }

    Ok(())
}

#[laravel::test]
async fn from_works_alongside_a_list_query(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let flour = flour(&s.alpha).await?;

    let url = format!(
        "/alpha/products/create?search=flour&sort=-name&per_page=25&from={}&page=2",
        flour.id
    );
    let copy = copy_of(&app, &s.alpha_user, &url).await;
    assert_eq!(copy["name"], "Bread flour (copy)");

    Ok(())
}

#[laravel::test]
async fn a_guest_is_sent_to_log_in(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let flour = flour(&s.alpha).await?;

    app.get(copy_url("alpha", &flour)).await.assert_redirect();

    Ok(())
}

#[laravel::test]
async fn a_super_admin_can_duplicate_without_any_group(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let flour = flour(&s.beta).await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;
    join(&s.alpha, &admin).await?;

    let copy = copy_of(&app, &admin, &copy_url("alpha", &flour)).await;
    assert_eq!(copy["name"], "Bread flour (copy)");

    Ok(())
}

#[laravel::test]
async fn a_sales_user_without_products_create_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Sales Manager views products but doesn't create them.
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_manager"]).await?;
    let flour = flour(&s.alpha).await?;

    app.get(copy_url("alpha", &flour))
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    // The refusal comes before the lookup: an unknown id is refused too, not reported missing.
    app.get("/alpha/products/create?from=999999")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn creating_in_one_company_does_not_allow_duplicating_in_another(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let flour = flour(&s.alpha).await?;
    // Manages the catalog in Alpha, only a sales user in Beta.
    let user = create!(User::factory() { name: "Two Hats", email: "hats@member.test" }).await?;
    join(&s.alpha, &user).await?;
    join(&s.beta, &user).await?;
    put_in_groups(&s.alpha, &user, &["inventory_manager"]).await?;
    put_in_groups(&s.beta, &user, &["sales_manager"]).await?;

    app.get(copy_url("beta", &flour))
        .acting_as(&user)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_cannot_use_betas_create_url(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let flour = flour(&s.beta).await?;

    // Alpha's product and Beta's product alike: Beta's form is out of reach.
    for url in [
        copy_url("beta", &flour),
        "/beta/products/create".to_owned(),
        "/beta/products/create?from=abc".to_owned(),
    ] {
        let status = app.get(&url).acting_as(&s.alpha_user).await.status().as_u16();
        assert!(status == 403 || status == 404, "{url}: {status}");
    }

    Ok(())
}

#[laravel::test]
async fn creating_the_copy_writes_one_entry_and_a_failed_create_writes_none(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    let flour = flour(&s.alpha).await?;
    let copy = copy_of(&app, &s.alpha_user, &copy_url("alpha", &flour)).await;
    let logs = AuditLog::query().count().await?;

    // A create that fails (the original's barcode typed in) saves and logs nothing.
    let mut taken_barcode = create_form(&copy);
    taken_barcode["barcode"] = json!("4800000000024");
    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(taken_barcode)
        .await
        .assert_invalid(&["barcode"]);
    assert_eq!(
        AuditLog::query().count().await?,
        logs,
        "a refused create writes nothing"
    );
    assert_eq!(Product::query().count().await?, 1);

    app.post("/alpha/products")
        .acting_as(&s.alpha_user)
        .json(create_form(&copy))
        .await
        .assert_redirect();
    assert_eq!(AuditLog::query().count().await?, logs + 1, "one product.created entry");
    let created = Product::query()
        .filter(Product::name.eq(copy["name"].as_str().expect("a name")))
        .first_or_fail()
        .await?;
    assert_ne!(created.sku, flour.sku, "the copy gets its own automatic SKU");
    assert_eq!(created.barcode, None);
    assert_eq!(created.sale_price, Some("50".parse::<Decimal>()?));
    assert_eq!(created.price_currency.as_deref(), Some("PHP"));
    assert_eq!(created.image_version, None);
    assert_eq!(created.category_id, flour.category_id);

    Ok(())
}

#[laravel::test]
async fn a_copy_in_another_currency_creates_without_the_price(app: Application) -> laravel::Result<()> {
    let s = managers().await?;
    use_currency(&s.beta, "USD").await?;
    let flour = flour(&s.alpha).await?;

    let copy = copy_of(&app, &s.beta_user, &copy_url("beta", &flour)).await;
    assert_eq!(copy["salePrice"], Value::Null);
    app.post("/beta/products")
        .acting_as(&s.beta_user)
        .json(create_form(&copy))
        .await
        .assert_redirect();
    let created = Product::query()
        .filter(Product::name.eq(copy["name"].as_str().expect("a name")))
        .first_or_fail()
        .await?;
    assert_eq!(created.sale_price, None);
    assert_eq!(created.price_currency, None);
    assert_eq!(created.owner_company_id, s.beta.id);

    Ok(())
}
