//! Sprint 17 slice B2: the sale price lookup with pricelists (`pricing::sale_price`).

use crate::support::{customer, pricelist, product, rule, set_customer_pricelist, two_companies, use_currency};
use app::audit;
use app::models::{Company, CompanyProduct, Partner, Pricelist, Product};
use app::pricing::{self, SalePrice};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;

const DAY: &str = "2026-06-15";

fn day(text: &str) -> Date {
    text.parse().expect("a date")
}

fn number(text: &str) -> Decimal {
    text.parse().expect("a number")
}

/// The lookup for `quantity` stock units on `date`, with the price as text ("11.2500").
async fn lookup(
    company: &Company,
    customer: Option<&Partner>,
    product: &Product,
    quantity: &str,
    date: &str,
) -> laravel::Result<SalePrice> {
    pricing::sale_price(
        company,
        customer.map(|customer| customer.id),
        product,
        &number(quantity),
        day(date),
    )
    .await
}

fn from_pricelist(price: &SalePrice, pricelist: &Pricelist) -> Option<String> {
    match price {
        SalePrice::Pricelist {
            price, pricelist_id, ..
        } if *pricelist_id == pricelist.id => Some(price.to_string()),
        _ => None,
    }
}

fn from_company(price: &SalePrice) -> Option<String> {
    match price {
        SalePrice::Company { price } => Some(price.to_string()),
        _ => None,
    }
}

/// `company`'s own sale price for `product`.
async fn price_here(company: &Company, product: &Product, price: &str) -> laravel::Result<()> {
    audit::transaction(async || {
        create!(CompanyProduct::factory().for_product(product) {
            company_id: company.id,
            sale_price: Some(number(price)),
        })
        .await
    })
    .await?;
    Ok(())
}

/// The shared sale price, saved in `currency`.
async fn shared_price(product: &Product, price: &str, currency: &str) -> laravel::Result<Product> {
    let mut product = product.clone();
    audit::transaction(async || {
        update!(product {
            sale_price: Some(number(price)),
            price_currency: Some(currency.to_owned()),
        })
        .await
    })
    .await?;
    Ok(product)
}

#[laravel::test]
async fn a_minimum_quantity_applies_from_that_quantity(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;
    price_here(&s.alpha, &bolt, "12.50").await?;
    let list = pricelist(&s.alpha, "PHP", vec![rule(Some(&bolt)).fixed("9.5").min("10")]).await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&list)).await?;

    let at_ten = lookup(&s.alpha, Some(&acme), &bolt, "10", DAY).await?;
    assert_eq!(from_pricelist(&at_ten, &list).as_deref(), Some("9.5000"));
    let at_nine = lookup(&s.alpha, Some(&acme), &bolt, "9", DAY).await?;
    assert_eq!(from_company(&at_nine).as_deref(), Some("12.5000"));
    Ok(())
}

#[laravel::test]
async fn a_rule_counts_only_between_its_dates_both_included(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;
    price_here(&s.alpha, &bolt, "12.50").await?;
    let june = rule(Some(&bolt)).fixed("10").from("2026-06-01").to("2026-06-30");
    let list = pricelist(&s.alpha, "PHP", vec![june]).await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&list)).await?;

    for inside in ["2026-06-01", "2026-06-30"] {
        let price = lookup(&s.alpha, Some(&acme), &bolt, "1", inside).await?;
        assert_eq!(from_pricelist(&price, &list).as_deref(), Some("10.0000"), "{inside}");
    }
    // Not yet valid, then expired.
    for outside in ["2026-05-31", "2026-07-01"] {
        let price = lookup(&s.alpha, Some(&acme), &bolt, "1", outside).await?;
        assert_eq!(from_company(&price).as_deref(), Some("12.5000"), "{outside}");
    }
    Ok(())
}

#[laravel::test]
async fn a_product_rule_beats_an_all_products_rule(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;
    let list = pricelist(
        &s.alpha,
        "PHP",
        vec![rule(None).fixed("5").min("100"), rule(Some(&bolt)).fixed("7")],
    )
    .await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&list)).await?;

    let bolt_price = lookup(&s.alpha, Some(&acme), &bolt, "100", DAY).await?;
    assert_eq!(from_pricelist(&bolt_price, &list).as_deref(), Some("7.0000"));
    let nut_price = lookup(&s.alpha, Some(&acme), &nut, "100", DAY).await?;
    assert_eq!(from_pricelist(&nut_price, &list).as_deref(), Some("5.0000"));
    Ok(())
}

#[laravel::test]
async fn a_discount_comes_off_the_price_here_and_a_fixed_price_gives_itself(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = shared_price(&product(&s.alpha, "Hex nut M8", "NUT-M8").await?, "12.50", "PHP").await?;
    let washer = product(&s.alpha, "Washer M8", "WASHER-M8").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;
    price_here(&s.alpha, &bolt, "12.50").await?;
    let list = pricelist(
        &s.alpha,
        "PHP",
        vec![rule(None).discount("10"), rule(Some(&washer)).fixed("3.25")],
    )
    .await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&list)).await?;

    let from_own = lookup(&s.alpha, Some(&acme), &bolt, "1", DAY).await?;
    assert_eq!(from_pricelist(&from_own, &list).as_deref(), Some("11.2500"));
    let from_shared = lookup(&s.alpha, Some(&acme), &nut, "1", DAY).await?;
    assert_eq!(from_pricelist(&from_shared, &list).as_deref(), Some("11.2500"));
    let fixed = lookup(&s.alpha, Some(&acme), &washer, "1", DAY).await?;
    assert_eq!(from_pricelist(&fixed, &list).as_deref(), Some("3.2500"));
    Ok(())
}

#[laravel::test]
async fn a_discount_without_a_price_falls_to_the_next_rule(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    // Its shared price is in another currency: no price here either.
    let nut = shared_price(&product(&s.alpha, "Hex nut M8", "NUT-M8").await?, "12.50", "USD").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;
    let list = pricelist(
        &s.alpha,
        "PHP",
        vec![rule(Some(&bolt)).discount("10"), rule(None).fixed("8")],
    )
    .await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&list)).await?;

    let bolt_price = lookup(&s.alpha, Some(&acme), &bolt, "1", DAY).await?;
    assert_eq!(from_pricelist(&bolt_price, &list).as_deref(), Some("8.0000"));

    let only_discount = pricelist(&s.alpha, "PHP", vec![rule(None).discount("10")]).await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&only_discount)).await?;
    assert_eq!(lookup(&s.alpha, Some(&acme), &nut, "1", DAY).await?, SalePrice::NoPrice);
    Ok(())
}

#[laravel::test]
async fn an_archived_pricelist_is_ignored(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;
    price_here(&s.alpha, &bolt, "12.50").await?;
    let mut list = pricelist(&s.alpha, "PHP", vec![rule(None).fixed("5")]).await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&list)).await?;
    audit::transaction(async || update!(list { active: false }).await).await?;

    let price = lookup(&s.alpha, Some(&acme), &bolt, "1", DAY).await?;
    assert_eq!(from_company(&price).as_deref(), Some("12.5000"));
    Ok(())
}

#[laravel::test]
async fn a_pricelist_in_another_currency_is_ignored(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;
    price_here(&s.alpha, &bolt, "12.50").await?;

    // A stored id never counts on its own: given straight in the database...
    let dollars = pricelist(&s.alpha, "USD", vec![rule(None).fixed("5")]).await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&dollars)).await?;
    let price = lookup(&s.alpha, Some(&acme), &bolt, "1", DAY).await?;
    assert_eq!(from_company(&price).as_deref(), Some("12.5000"));

    // ...or given in pesos before the company changed its currency.
    let pesos = pricelist(&s.alpha, "PHP", vec![rule(None).fixed("5")]).await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&pesos)).await?;
    assert_eq!(
        from_pricelist(&lookup(&s.alpha, Some(&acme), &bolt, "1", DAY).await?, &pesos).as_deref(),
        Some("5.0000")
    );
    // Known gap, not intended behaviour: `company_products.sale_price` has no currency, so the
    // price saved in pesos is still returned after the switch to dollars. To be handled when
    // company currency editing lands (refuse the change or clear the prices).
    use_currency(&s.alpha, "USD").await?;
    let alpha = Company::query()
        .filter(Company::id.eq(s.alpha.id))
        .first_or_fail()
        .await?;
    let price = lookup(&alpha, Some(&acme), &bolt, "1", DAY).await?;
    assert_eq!(from_company(&price).as_deref(), Some("12.5000"));
    Ok(())
}

#[laravel::test]
async fn without_a_pricelist_the_price_here_then_the_shared_price_in_this_currency(
    _app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = shared_price(&product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?, "15", "PHP").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;

    // A customer without a pricelist, and no customer at all, read the shared price...
    for buyer in [Some(&acme), None] {
        assert_eq!(
            lookup(&s.beta, buyer, &bolt, "1", DAY).await?,
            SalePrice::Shared {
                price: number("15.0000")
            }
        );
    }
    // ...until Beta sets its own...
    price_here(&s.beta, &bolt, "14").await?;
    let price = lookup(&s.beta, Some(&acme), &bolt, "1", DAY).await?;
    assert_eq!(from_company(&price).as_deref(), Some("14.0000"));

    // ...and a shared price in another currency is never used, nor converted.
    let dollars = shared_price(&bolt, "15", "USD").await?;
    assert_eq!(
        lookup(&s.alpha, Some(&acme), &dollars, "1", DAY).await?,
        SalePrice::NoPrice
    );
    Ok(())
}

#[laravel::test]
async fn alphas_customer_pricelist_never_applies_in_beta(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;
    price_here(&s.beta, &bolt, "14").await?;
    let list = pricelist(&s.alpha, "PHP", vec![rule(None).fixed("5")]).await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&list)).await?;

    let in_alpha = lookup(&s.alpha, Some(&acme), &bolt, "1", DAY).await?;
    assert_eq!(from_pricelist(&in_alpha, &list).as_deref(), Some("5.0000"));
    let in_beta = lookup(&s.beta, Some(&acme), &bolt, "1", DAY).await?;
    assert_eq!(from_company(&in_beta).as_deref(), Some("14.0000"));

    // Beta giving the customer no pricelist of its own changes nothing.
    set_customer_pricelist(&s.beta, &acme, None).await?;
    let in_beta = lookup(&s.beta, Some(&acme), &bolt, "1", DAY).await?;
    assert_eq!(from_company(&in_beta).as_deref(), Some("14.0000"));
    Ok(())
}

#[laravel::test]
async fn betas_customer_pricelist_never_applies_in_alpha(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;
    price_here(&s.alpha, &bolt, "12.50").await?;
    let list = pricelist(&s.beta, "PHP", vec![rule(None).fixed("5")]).await?;
    set_customer_pricelist(&s.beta, &acme, Some(&list)).await?;

    let in_alpha = lookup(&s.alpha, Some(&acme), &bolt, "1", DAY).await?;
    assert_eq!(from_company(&in_alpha).as_deref(), Some("12.5000"));
    Ok(())
}
