//! The database's own guards on the catalog, below the handlers' friendly checks.

use app::models::{Company, CompanyProduct, Product, Unit, UnitCategory};
use app::unique::explain_unique_violation;
use laravel::db;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::validation::{InvalidInput, invalid};

#[laravel::test]
async fn a_products_units_must_be_in_its_unit_category(_app: Application) -> laravel::Result<()> {
    let created = create!(Product::factory() {
        unit_category_id: UnitCategory::COUNT,
        purchase_unit_id: Unit::KG,
    })
    .await;
    assert!(
        created.is_err_and(|error| db::is_foreign_key_violation(&error)),
        "a kg purchase unit on a product counted in pcs"
    );

    Ok(())
}

#[laravel::test]
async fn skus_are_unique_ignoring_case(_app: Application) -> laravel::Result<()> {
    create!(Product::factory() { sku: "HB-M8" }).await?;

    let created = create!(Product::factory() { sku: "hb-m8" }).await;
    assert!(created.is_err_and(|error| db::is_unique_violation(&error)));

    Ok(())
}

#[laravel::test]
async fn barcodes_are_unique_when_present(_app: Application) -> laravel::Result<()> {
    create!(Product::factory() { barcode: Some("4801234567890") }).await?;
    let created = create!(Product::factory() { barcode: Some("4801234567890") }).await;
    assert!(created.is_err_and(|error| db::is_unique_violation(&error)));

    create!(Product::factory() { barcode: None::<String> }).await?;
    create!(Product::factory() { barcode: None::<String> }).await?;

    Ok(())
}

#[laravel::test]
async fn a_unit_factor_must_be_above_zero(_app: Application) -> laravel::Result<()> {
    let created = create!(Unit::factory() { factor: Decimal::from(0) }).await;
    assert!(created.is_err_and(|error| db::is_check_violation(&error)));

    Ok(())
}

#[laravel::test]
async fn a_sale_price_cannot_be_negative(_app: Application) -> laravel::Result<()> {
    let created = create!(CompanyProduct::factory() { sale_price: Some(Decimal::from(-1)) }).await;
    assert!(created.is_err_and(|error| db::is_check_violation(&error)));

    Ok(())
}

#[laravel::test]
async fn a_companys_purchase_unit_must_be_in_the_products_unit_category(_app: Application) -> laravel::Result<()> {
    let company = Company::factory().create().await?;
    let bolt = Product::factory().create().await?;

    let wrong_unit = create!(CompanyProduct::factory().for_product(&bolt) {
        company_id: company.id,
        purchase_unit_id: Some(Unit::KG),
    })
    .await;
    assert!(
        wrong_unit.is_err_and(|error| db::is_foreign_key_violation(&error)),
        "a kg purchase unit for a product counted in pcs"
    );

    // Claiming another unit category than the product's doesn't get past it either.
    let wrong_category = create!(CompanyProduct::factory().for_product(&bolt) {
        company_id: company.id,
        unit_category_id: UnitCategory::WEIGHT,
        purchase_unit_id: Some(Unit::KG),
    })
    .await;
    assert!(wrong_category.is_err_and(|error| db::is_foreign_key_violation(&error)));

    let box_of_12 = create!(Unit::factory() { name: "Box of 12", factor: Decimal::from(12) }).await?;
    create!(CompanyProduct::factory().for_product(&bolt) {
        company_id: company.id,
        purchase_unit_id: Some(box_of_12.id),
    })
    .await?;

    Ok(())
}

#[laravel::test]
async fn a_unique_violation_gets_the_checks_error(_app: Application) -> laravel::Result<()> {
    create!(Product::factory() { sku: "HB-M8" }).await?;
    let duplicate = || async { create!(Product::factory() { sku: "HB-M8" }).await };

    // The check now sees the other save, so its error replaces the database's.
    let explained = explain_unique_violation(duplicate().await, async || {
        invalid!(sku => "Already used by Hex bolt M8.");
    })
    .await;
    let error = explained.expect_err("still refused");
    assert!(error.downcast_ref::<InvalidInput>().is_some(), "{error}");

    // If the check finds nothing, the original error stays.
    let unexplained = explain_unique_violation(duplicate().await, async || Ok(())).await;
    assert!(unexplained.is_err_and(|error| db::is_unique_violation(&error)));

    // Other failures pass through without running the check.
    let factor_zero = create!(Unit::factory() { factor: Decimal::from(0) }).await;
    let passed = explain_unique_violation(factor_zero, async || panic!("not a unique violation")).await;
    assert!(passed.is_err_and(|error| db::is_check_violation(&error)));

    Ok(())
}
