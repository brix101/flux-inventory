mod support;

use app::models::{CompanyProduct, Product, ProductType, User};
use app::seeders;
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::prelude::*;
use serde_json::Value;

#[laravel::test]
async fn the_dev_seeder_fills_the_catalog(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    app.seed(seeders::database).await;

    let products = Product::query().get().await?;
    assert!(products.len() > 100, "got {} products", products.len());
    assert!(products.iter().any(|p| p.product_type == ProductType::Service));
    assert!(products.iter().any(|p| !p.active), "a few archived products");
    assert!(products.iter().any(|p| p.barcode.is_some()));
    assert!(products.iter().any(|p| p.category_id.is_none()));

    let settings = CompanyProduct::query().get().await?;
    let decimals = |value: &laravel::numeric::Decimal| value.normalized().fractional_digit_count();
    assert!(
        products
            .iter()
            .filter_map(|p| p.sale_price.as_ref())
            .chain(settings.iter().filter_map(|row| row.sale_price.as_ref()))
            .any(|price| decimals(price) >= 3),
        "some prices use more than 2 decimals"
    );
    assert!(settings.iter().any(|row| !row.active), "a few products hidden in Beta");

    let ana = User::query()
        .filter(User::email.eq("ana@flux.test"))
        .first_or_fail()
        .await?;
    let page = app
        .get("/alpha/products")
        .acting_as(&ana)
        .await
        .assert_ok()
        .assert_inertia();
    let rows = page.prop("products.data").and_then(Value::as_array).map_or(0, Vec::len);
    assert_eq!(rows, 50, "the first page is full");

    Ok(())
}

/// Fixed lists, no faker: every seed gives the same catalog, fast, with no audit entries, and
/// Alpha's and Beta's lists differ the way the plan asks.
#[laravel::test]
async fn the_dev_seeder_gives_the_same_fixed_catalog_quickly(app: Application) -> laravel::Result<()> {
    use app::models::{AuditLog, Company, Unit};
    use laravel::numeric::Decimal;

    let _disk = storage::fake("local")?;
    let started = std::time::Instant::now();
    app.seed(seeders::database).await;
    let took = started.elapsed();
    assert!(took.as_secs() < 10, "seeding took {took:?}");

    // Fixed names, SKUs and prices.
    let bolt = Product::query()
        .filter(Product::sku.eq("FAS-BLT-002"))
        .first_or_fail()
        .await?;
    assert_eq!(bolt.name, "Hex bolt M8");
    let alpha = Company::query()
        .filter(Company::code.eq("alpha"))
        .first_or_fail()
        .await?;
    let beta = Company::query()
        .filter(Company::code.eq("beta"))
        .first_or_fail()
        .await?;
    let bolt_alpha = CompanyProduct::for_company(alpha.id, bolt.id)
        .await?
        .expect("Alpha keeps its cost");
    assert_eq!(
        bolt.price_used(Some(&bolt_alpha), &alpha.currency)
            .map(|(price, _)| price.normalized()),
        Some("5.75".parse::<Decimal>()?)
    );

    let products = Product::query().get().await?;
    let mut skus: Vec<String> = products.iter().map(|p| p.sku.to_lowercase()).collect();
    skus.sort();
    skus.dedup();
    assert_eq!(skus.len(), products.len(), "unique SKUs");
    assert!(
        (120..=200).contains(&products.len()),
        "about 150 products, got {}",
        products.len()
    );
    // Owned by Alpha and by Beta; a shared price, in the owner's currency, on most.
    let owned_by = |company: &Company| products.iter().filter(|p| p.owner_company_id == company.id).count();
    assert!(owned_by(&alpha) > 0 && owned_by(&beta) > 0);
    assert_eq!(owned_by(&alpha) + owned_by(&beta), products.len());
    let shared = products.iter().filter(|p| p.sale_price.is_some()).count();
    assert!(shared * 4 > products.len() * 3, "shared prices on most, got {shared}");
    assert!(
        products
            .iter()
            .all(|p| p.sale_price.is_some() == (p.price_currency.as_deref() == Some(alpha.currency.as_str())))
    );

    let archived = products.iter().filter(|p| !p.active).count();
    assert!((3..=15).contains(&archived), "a few archived, got {archived}");
    assert!(products.iter().any(|p| p.product_type == ProductType::Stocked));
    assert!(products.iter().filter(|p| p.barcode.is_some()).count() >= 30);

    // A pack unit and a weight unit, in use.
    for name in ["Box of 100", "kg"] {
        let unit = Unit::query().filter(Unit::name.eq(name)).first_or_fail().await?;
        assert!(
            products
                .iter()
                .any(|p| p.stock_unit_id == unit.id || p.purchase_unit_id == unit.id),
            "{name} is used"
        );
    }

    // Hidden in Beta only; reorder levels in Alpha only; at most 4 decimals on money.
    let settings = CompanyProduct::query().get().await?;
    assert!(
        settings
            .iter()
            .filter(|row| !row.active)
            .all(|row| row.company_id == beta.id)
    );
    assert!(settings.iter().any(|row| !row.active));
    assert!(
        settings
            .iter()
            .any(|row| row.company_id == beta.id && row.sale_price.is_some()),
        "a few Beta prices of its own"
    );
    let with_level = settings.iter().filter(|row| row.reorder_level.is_some());
    assert!(with_level.clone().count() > 0);
    assert!(with_level.clone().all(|row| row.company_id == alpha.id));
    for row in &settings {
        let places = |value: &Decimal| value.normalized().fractional_digit_count();
        assert!(places(&row.average_cost) <= 4);
        assert!(row.sale_price.as_ref().is_none_or(|price| places(price) <= 4));
        assert!(row.sale_price.as_ref().is_none_or(|price| *price >= Decimal::from(0)));
    }
    assert!(
        products
            .iter()
            .filter_map(|p| p.sale_price.as_ref())
            .any(|price| price.normalized().fractional_digit_count() == 2),
        "some prices use 2 decimals"
    );

    // Seeding writes no history of its own: the catalog, users and settings log nothing. The only
    // entries are the default groups' permissions, which `access::create_default_groups` logs for
    // every new company (9 groups in each of Alpha and Beta), as "System".
    let logs = AuditLog::query().get().await?;
    assert!(
        logs.iter()
            .all(|log| log.record_type == "group" && log.event == "group.changed" && log.user_id.is_none()),
        "unexpected entries: {:?}",
        logs.iter()
            .filter(|log| log.record_type != "group")
            .map(|log| (&log.record_type, &log.event, &log.record_label))
            .collect::<Vec<_>>()
    );
    assert_eq!(logs.len(), 18);
    assert!(logs.iter().all(|log| log.owner_company_id.is_none()));

    // Ben sees Beta's own list and opens a product Ana's company priced.
    let ben = User::query()
        .filter(User::email.eq("ben@flux.test"))
        .first_or_fail()
        .await?;
    let ana = User::query()
        .filter(User::email.eq("ana@flux.test"))
        .first_or_fail()
        .await?;
    let alpha_page = app
        .get("/alpha/products")
        .acting_as(&ana)
        .await
        .assert_ok()
        .assert_inertia();
    let alpha_rows = alpha_page.prop("products.data").cloned().expect("rows");
    let beta_page = app
        .get("/beta/products")
        .acting_as(&ben)
        .await
        .assert_ok()
        .assert_inertia();
    let beta_rows = beta_page.prop("products.data").cloned().expect("rows");
    assert_ne!(alpha_rows, beta_rows, "the lists differ");
    app.get(format!("/beta/products/{}", bolt.id))
        .acting_as(&ben)
        .await
        .assert_ok()
        .assert_inertia()
        .component("products/Form");

    Ok(())
}

/// About 20 products get a picture, written as the optimizer writes an upload's (both sizes, no
/// original); the others show the placeholder. Reseeding clears the old folders first.
#[laravel::test]
async fn the_dev_seeder_gives_about_20_products_an_image(app: Application) -> laravel::Result<()> {
    use app::models::ImageSize;

    let disk = storage::fake("local")?;
    storage::put("products/999999/stale/96.webp", "left from an earlier seed").await?;
    app.seed(seeders::database).await;

    let products = Product::query().get().await?;
    let with_image: Vec<&Product> = products.iter().filter(|p| p.image_version.is_some()).collect();
    assert!(
        (15..=25).contains(&with_image.len()),
        "about 20 images, got {}",
        with_image.len()
    );
    assert!(products.iter().all(|p| p.image_pending_version.is_none()));
    for product in &with_image {
        let folder = Product::image_folder(product.id, product.image_version.as_deref().unwrap());
        for size in ImageSize::ALL {
            disk.assert_exists(&format!("{folder}/{}", size.file_name())).await;
        }
    }
    let files: Vec<String> = storage::all_files("products")?.try_collect().await?;
    assert_eq!(
        files.len(),
        with_image.len() * 2,
        "two sizes each, no originals: {files:?}"
    );
    disk.assert_missing("products/999999/stale/96.webp").await;

    // Seeding writes no image history.
    let logs = app::models::AuditLog::query()
        .filter(app::models::AuditLog::record_type.eq("product"))
        .count()
        .await?;
    assert_eq!(logs, 0);

    Ok(())
}
