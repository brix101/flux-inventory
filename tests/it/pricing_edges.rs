//! Sprint 17 slice B2, edges: the sale price lookup (`pricing::sale_price`) on ties, boundaries,
//! zero and full discounts, stale or missing settings and rounding of large prices.

use crate::support::{customer, pricelist, product, rule, set_customer_pricelist, two_companies};
use app::audit;
use app::models::{
    Company, CompanyPartner, CompanyProduct, Partner, Pricelist, PricelistItem, PricelistItemKind, Product,
};
use app::pricing::{self, SalePrice};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;

const DAY: &str = "2026-06-15";

fn number(text: &str) -> Decimal {
    text.parse().expect("a number")
}

async fn lookup(
    company: &Company,
    customer: Option<i64>,
    product: &Product,
    quantity: &str,
    date: &str,
) -> laravel::Result<SalePrice> {
    let date: Date = date.parse().expect("a date");
    pricing::sale_price(company, customer, product, &number(quantity), date).await
}

/// The price and rule id when it came from `pricelist`.
fn from_pricelist(price: &SalePrice, pricelist: &Pricelist) -> Option<(String, i64)> {
    match price {
        SalePrice::Pricelist {
            price,
            pricelist_id,
            rule_id,
        } if *pricelist_id == pricelist.id => Some((price.to_string(), *rule_id)),
        _ => None,
    }
}

fn price_text(price: &SalePrice) -> Option<String> {
    price.price().map(ToString::to_string)
}

async fn rules_of(pricelist: &Pricelist) -> laravel::Result<Vec<PricelistItem>> {
    PricelistItem::query()
        .filter(PricelistItem::pricelist_id.eq(pricelist.id))
        .order_by(PricelistItem::id)
        .get()
        .await
}

/// `company`'s own sale price for `product` (and whether it shows the product there).
async fn settings_here(
    company: &Company,
    product: &Product,
    price: Option<&str>,
    active: bool,
) -> laravel::Result<CompanyProduct> {
    audit::transaction(async || {
        create!(CompanyProduct::factory().for_product(product) {
            company_id: company.id,
            sale_price: price.map(number),
            active: active,
        })
        .await
    })
    .await
}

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

struct Setup {
    alpha: Company,
    beta: Company,
    bolt: Product,
    acme: Partner,
}

/// Alpha sells the bolt at 12.50 to Acme Retail (a customer with no settings yet).
async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let acme = customer(&s.alpha, "Acme Retail").await?;
    settings_here(&s.alpha, &bolt, Some("12.50"), true).await?;
    Ok(Setup {
        alpha: s.alpha,
        beta: s.beta,
        bolt,
        acme,
    })
}

// --- Ranking -----------------------------------------------------------------------------------

#[laravel::test]
async fn rules_tying_on_everything_but_id_give_the_newest(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let list = pricelist(
        &t.alpha,
        "PHP",
        vec![
            rule(Some(&t.bolt)).fixed("1").min("5").from("2026-06-01"),
            rule(Some(&t.bolt)).fixed("2").min("5").from("2026-06-01"),
            rule(Some(&t.bolt)).fixed("3").min("5").from("2026-06-01"),
        ],
    )
    .await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&list)).await?;
    let ids: Vec<i64> = rules_of(&list).await?.iter().map(|item| item.id).collect();

    let price = lookup(&t.alpha, Some(t.acme.id), &t.bolt, "5", DAY).await?;
    assert_eq!(from_pricelist(&price, &list), Some(("3.0000".to_owned(), ids[2])));

    // A newer rule shown first (position 0) still wins on its id, not its position.
    let newest = audit::transaction(async || {
        create!(PricelistItem {
            pricelist_id: list.id,
            product_id: Some(t.bolt.id),
            min_quantity: number("5"),
            kind: PricelistItemKind::Fixed,
            fixed_price: Some(number("4")),
            valid_from: Some("2026-06-01".parse::<Date>().expect("a date")),
            position: 0,
        })
        .await
    })
    .await?;
    let price = lookup(&t.alpha, Some(t.acme.id), &t.bolt, "5", DAY).await?;
    assert_eq!(from_pricelist(&price, &list), Some(("4.0000".to_owned(), newest.id)));
    Ok(())
}

#[laravel::test]
async fn a_one_day_rule_counts_only_on_that_day(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let list = pricelist(&t.alpha, "PHP", vec![rule(Some(&t.bolt)).fixed("7").from(DAY).to(DAY)]).await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&list)).await?;

    let on_the_day = lookup(&t.alpha, Some(t.acme.id), &t.bolt, "1", DAY).await?;
    assert_eq!(
        from_pricelist(&on_the_day, &list).map(|(price, _)| price).as_deref(),
        Some("7.0000")
    );
    for other in ["2026-06-14", "2026-06-16"] {
        let price = lookup(&t.alpha, Some(t.acme.id), &t.bolt, "1", other).await?;
        assert_eq!(
            price,
            SalePrice::Company {
                price: number("12.5000")
            },
            "{other}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_minimum_counts_at_exactly_that_quantity_and_zero_counts_from_nothing(
    _app: Application,
) -> laravel::Result<()> {
    let t = setup().await?;
    let list = pricelist(
        &t.alpha,
        "PHP",
        vec![
            rule(Some(&t.bolt)).fixed("9").min("0"),
            rule(Some(&t.bolt)).fixed("8").min("2.5"),
        ],
    )
    .await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&list)).await?;

    let price = |quantity: &'static str| {
        let (alpha, acme, bolt) = (t.alpha.clone(), t.acme.id, t.bolt.clone());
        async move {
            price_text(
                &lookup(&alpha, Some(acme), &bolt, quantity, DAY)
                    .await
                    .expect("a lookup"),
            )
        }
    };
    // Exactly at the minimum, whatever the scale it is written in.
    assert_eq!(price("2.5").await.as_deref(), Some("8.0000"));
    assert_eq!(price("2.500").await.as_deref(), Some("8.0000"));
    assert_eq!(price("2.499").await.as_deref(), Some("9.0000"));
    // A minimum of 0 applies to a quantity of 0, not to a negative one.
    assert_eq!(price("0").await.as_deref(), Some("9.0000"));
    assert_eq!(price("-1").await.as_deref(), Some("12.5000"));
    Ok(())
}

// --- Discounts and fixed prices ------------------------------------------------------------------

#[laravel::test]
async fn a_zero_discount_gives_the_price_here_and_a_full_one_gives_zero(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let nut = product(&t.alpha, "Hex nut M8", "NUT-M8").await?;
    let list = pricelist(
        &t.alpha,
        "PHP",
        vec![rule(Some(&t.bolt)).discount("0"), rule(Some(&nut)).discount("100")],
    )
    .await?;
    settings_here(&t.alpha, &nut, Some("3.3333"), true).await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&list)).await?;

    let bolt = lookup(&t.alpha, Some(t.acme.id), &t.bolt, "1", DAY).await?;
    assert_eq!(
        from_pricelist(&bolt, &list).map(|(price, _)| price).as_deref(),
        Some("12.5000")
    );
    let nut = lookup(&t.alpha, Some(t.acme.id), &nut, "1", DAY).await?;
    assert_eq!(
        from_pricelist(&nut, &list).map(|(price, _)| price).as_deref(),
        Some("0.0000")
    );
    Ok(())
}

#[laravel::test]
async fn a_fixed_price_of_zero_is_a_price_not_a_gap(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let list = pricelist(
        &t.alpha,
        "PHP",
        vec![rule(None).fixed("5"), rule(Some(&t.bolt)).fixed("0")],
    )
    .await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&list)).await?;

    let price = lookup(&t.alpha, Some(t.acme.id), &t.bolt, "1", DAY).await?;
    assert_eq!(
        from_pricelist(&price, &list).map(|(price, _)| price).as_deref(),
        Some("0.0000")
    );
    Ok(())
}

#[laravel::test]
async fn a_discount_off_a_shared_price_in_another_currency_falls_through(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    // No price of Alpha's own; the shared one is in dollars.
    let nut = shared_price(&product(&t.alpha, "Hex nut M8", "NUT-M8").await?, "20", "USD").await?;
    let list = pricelist(
        &t.alpha,
        "PHP",
        vec![
            rule(Some(&nut)).discount("10"),
            rule(None).discount("5").min("1"),
            rule(None).fixed("6.75"),
        ],
    )
    .await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&list)).await?;
    let ids: Vec<i64> = rules_of(&list).await?.iter().map(|item| item.id).collect();

    // Both discounts have nothing to come off: the All products fixed price applies.
    let price = lookup(&t.alpha, Some(t.acme.id), &nut, "1", DAY).await?;
    assert_eq!(from_pricelist(&price, &list), Some(("6.7500".to_owned(), ids[2])));
    // Once the shared price is in pesos, the product rule's discount comes off it, never converted.
    let nut = shared_price(&nut, "20", "PHP").await?;
    let price = lookup(&t.alpha, Some(t.acme.id), &nut, "1", DAY).await?;
    assert_eq!(from_pricelist(&price, &list), Some(("18.0000".to_owned(), ids[0])));
    Ok(())
}

#[laravel::test]
async fn a_large_price_rounds_its_discount_half_up_to_4_decimals(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let big = product(&t.alpha, "Crane", "CRANE").await?;
    let bigger = product(&t.alpha, "Ship", "SHIP").await?;
    // The largest prices NUMERIC(14,4) holds.
    settings_here(&t.alpha, &big, Some("9999999999.9997"), true).await?;
    settings_here(&t.alpha, &bigger, Some("9999999999.9999"), true).await?;
    let list = pricelist(
        &t.alpha,
        "PHP",
        vec![rule(Some(&big)).discount("50"), rule(Some(&bigger)).discount("33.33")],
    )
    .await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&list)).await?;

    // 4999999999.99985: half up gives ...9999 (half even would give ...9998).
    let price = lookup(&t.alpha, Some(t.acme.id), &big, "1", DAY).await?;
    assert_eq!(price_text(&price).as_deref(), Some("4999999999.9999"));
    // 9999999999.9999 × 0.6667 = 6666999999.99993333: exact, then rounded once.
    let price = lookup(&t.alpha, Some(t.acme.id), &bigger, "1", DAY).await?;
    assert_eq!(price_text(&price).as_deref(), Some("6666999999.9999"));
    Ok(())
}

#[laravel::test]
async fn a_discount_rounds_half_up_on_a_small_price(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let pin = product(&t.alpha, "Pin", "PIN").await?;
    // 0.0001 × 0.5 = 0.00005 rounds up to 0.0001 (half even would give 0.0000).
    settings_here(&t.alpha, &pin, Some("0.0001"), true).await?;
    let half = pricelist(&t.alpha, "PHP", vec![rule(Some(&pin)).discount("50")]).await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&half)).await?;
    let price = lookup(&t.alpha, Some(t.acme.id), &pin, "1", DAY).await?;
    assert_eq!(price_text(&price).as_deref(), Some("0.0001"));
    Ok(())
}

// --- What counts as the customer's pricelist ---------------------------------------------------

#[laravel::test]
async fn a_pricelist_archived_after_it_was_given_stops_and_restarts_with_it(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let mut list = pricelist(&t.alpha, "PHP", vec![rule(None).fixed("5")]).await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&list)).await?;
    let given = lookup(&t.alpha, Some(t.acme.id), &t.bolt, "1", DAY).await?;
    assert!(from_pricelist(&given, &list).is_some());

    audit::transaction(async || update!(list { active: false }).await).await?;
    // The customer keeps it, but it no longer prices anything.
    let row = CompanyPartner::for_company(t.alpha.id, t.acme.id)
        .await?
        .expect("Acme's settings");
    assert_eq!(row.pricelist_id, Some(list.id));
    assert_eq!(
        lookup(&t.alpha, Some(t.acme.id), &t.bolt, "1", DAY).await?,
        SalePrice::Company {
            price: number("12.5000")
        }
    );

    audit::transaction(async || update!(list { active: true }).await).await?;
    let again = lookup(&t.alpha, Some(t.acme.id), &t.bolt, "1", DAY).await?;
    assert!(from_pricelist(&again, &list).is_some());
    Ok(())
}

#[laravel::test]
async fn a_customer_without_settings_here_or_without_a_customer_gets_the_price_here(
    _app: Application,
) -> laravel::Result<()> {
    let t = setup().await?;
    assert!(
        CompanyPartner::for_company(t.alpha.id, t.acme.id).await?.is_none(),
        "no company_partners row yet"
    );
    let company_price = SalePrice::Company {
        price: number("12.5000"),
    };
    assert_eq!(
        lookup(&t.alpha, Some(t.acme.id), &t.bolt, "1", DAY).await?,
        company_price
    );
    assert_eq!(lookup(&t.alpha, None, &t.bolt, "1", DAY).await?, company_price);
    // An id that names no contact at all.
    assert_eq!(
        lookup(&t.alpha, Some(9_999_999), &t.bolt, "1", DAY).await?,
        company_price
    );
    Ok(())
}

#[laravel::test]
async fn a_pricelist_alpha_made_prices_betas_customer_when_beta_gives_it(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let list = pricelist(&t.alpha, "PHP", vec![rule(None).discount("10")]).await?;
    settings_here(&t.beta, &t.bolt, Some("20"), true).await?;
    set_customer_pricelist(&t.beta, &t.acme, Some(&list)).await?;

    // The discount comes off Beta's own price, not Alpha's.
    let in_beta = lookup(&t.beta, Some(t.acme.id), &t.bolt, "1", DAY).await?;
    assert_eq!(
        from_pricelist(&in_beta, &list).map(|(price, _)| price).as_deref(),
        Some("18.0000")
    );
    // Alpha never gave it to Acme: its own price.
    assert_eq!(
        lookup(&t.alpha, Some(t.acme.id), &t.bolt, "1", DAY).await?,
        SalePrice::Company {
            price: number("12.5000")
        }
    );
    Ok(())
}

/// What the lookup does with a product this company hid (its `company_products` row inactive) or an
/// archived product: it still prices them. The doc puts checks on the caller (Sprint 19's quotation
/// lines refuse hidden and archived products); this pins the behaviour so a change is noticed.
#[laravel::test]
async fn a_product_hidden_here_or_archived_is_still_priced(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let hidden = product(&t.alpha, "Old bolt", "OLD-BOLT").await?;
    settings_here(&t.alpha, &hidden, Some("4"), false).await?;
    let list = pricelist(&t.alpha, "PHP", vec![rule(None).discount("25")]).await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&list)).await?;

    let price = lookup(&t.alpha, Some(t.acme.id), &hidden, "1", DAY).await?;
    assert_eq!(
        from_pricelist(&price, &list).map(|(price, _)| price).as_deref(),
        Some("3.0000")
    );
    assert_eq!(
        lookup(&t.alpha, None, &hidden, "1", DAY).await?,
        SalePrice::Company {
            price: number("4.0000")
        }
    );

    let mut archived = t.bolt.clone();
    audit::transaction(async || update!(archived { active: false }).await).await?;
    let price = lookup(&t.alpha, Some(t.acme.id), &archived, "1", DAY).await?;
    assert_eq!(price_text(&price).as_deref(), Some("9.3750"));
    Ok(())
}

#[laravel::test]
async fn the_lookup_writes_no_history(_app: Application) -> laravel::Result<()> {
    let t = setup().await?;
    let list = pricelist(&t.alpha, "PHP", vec![rule(None).discount("10")]).await?;
    set_customer_pricelist(&t.alpha, &t.acme, Some(&list)).await?;
    let before = app::models::AuditLog::query().count().await?;
    lookup(&t.alpha, Some(t.acme.id), &t.bolt, "1", DAY).await?;
    lookup(&t.alpha, None, &t.bolt, "1", DAY).await?;
    assert_eq!(app::models::AuditLog::query().count().await?, before);
    Ok(())
}
