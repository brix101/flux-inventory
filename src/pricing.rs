//! The sale price lookup (Sprint 17), for Sprint 19's quotation lines: the price per stock unit a
//! company sells a product at to a customer, and where it came from.
//!
//! In order: the customer's pricelist in this company (active, in the company's currency), else
//! this company's own sale price, else the shared sale price when it is in the company's currency
//! (never converted). Read-only: nothing here writes or logs history.

use laravel::numeric::Decimal;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::models::{
    Company, CompanyPartner, CompanyProduct, PriceSource, Pricelist, PricelistItem, PricelistItemKind, Product,
};
use crate::money::round_half_up;

/// Prices per stock unit carry 4 decimals, as `NUMERIC(14,4)` stores them.
const PRICE_SCALE: i64 = 4;

/// A sale price per stock unit with its source (`source` in JSON: `pricelist`, `company`,
/// `shared` or `none`), so a page can say where it came from. Prices have 4 decimals.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "source", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum SalePrice {
    /// A rule of the customer's pricelist: its fixed price, or its discount off the price used here.
    Pricelist {
        price: Decimal,
        pricelist_id: i64,
        rule_id: i64,
    },
    /// This company's own sale price.
    Company { price: Decimal },
    /// The shared sale price, in this company's currency.
    Shared { price: Decimal },
    /// No price anywhere: the line starts at nothing for the user to fill in.
    #[serde(rename = "none")]
    NoPrice,
}

impl SalePrice {
    /// The price per stock unit, if there is one.
    pub fn price(&self) -> Option<&Decimal> {
        match self {
            SalePrice::Pricelist { price, .. } | SalePrice::Company { price } | SalePrice::Shared { price } => {
                Some(price)
            }
            SalePrice::NoPrice => None,
        }
    }
}

/// The price `company` sells `product` at to the customer (none for a sale without one), for
/// `quantity` in the product's stock unit on `date`, the company-local day of the document
/// (`numbering::company_today` for today).
///
/// The customer's pricelist counts only while it is active and in the company's currency, both
/// checked here, whatever was true when it was given. Of its rules for this product or All
/// products, valid on `date` (both ends inclusive) with a minimum quantity of at most `quantity`,
/// product rules come first, then the largest minimum quantity, then the latest start, then the
/// newest. A fixed rule gives its price; a discount takes its percentage off
/// [`Product::price_used`] here, rounded half up to 4 decimals, and without that price the next
/// rule applies. With no rule giving a price, the price used here applies, unchanged.
///
/// The caller checks the contact is still a customer here, not hidden or archived, and passes the
/// server's date (`numbering::company_today` or the document's) and the quantity in stock units
/// (Sprint 19); a `pricelist_id` kept on a former customer still applies.
pub async fn sale_price(
    company: &Company,
    customer_id: Option<i64>,
    product: &Product,
    quantity: &Decimal,
    date: Date,
) -> laravel::Result<SalePrice> {
    let settings = CompanyProduct::for_company(company.id, product.id).await?;
    let used = product.price_used(settings.as_ref(), &company.currency);

    if let Some(pricelist) = customer_pricelist(company, customer_id).await? {
        let items = PricelistItem::query()
            .filter(
                PricelistItem::pricelist_id.eq(pricelist.id)
                    & (PricelistItem::product_id.eq(product.id) | PricelistItem::product_id.is_null()),
            )
            .get()
            .await?;
        let rules: Vec<Rule<'_>> = items.iter().filter_map(Rule::of).collect();
        let base = used.as_ref().map(|(price, _)| price);
        if let Some((price, rule_id)) = best_price(&rules, quantity, date, base) {
            return Ok(SalePrice::Pricelist {
                price,
                pricelist_id: pricelist.id,
                rule_id,
            });
        }
    }

    Ok(match used {
        Some((price, PriceSource::Company)) => SalePrice::Company {
            price: price.with_scale(PRICE_SCALE),
        },
        Some((price, PriceSource::Shared)) => SalePrice::Shared {
            price: price.with_scale(PRICE_SCALE),
        },
        None => SalePrice::NoPrice,
    })
}

/// The customer's pricelist in `company`, only while it is active and in the company's currency:
/// the stored id alone is never trusted.
async fn customer_pricelist(company: &Company, customer_id: Option<i64>) -> laravel::Result<Option<Pricelist>> {
    let Some(customer_id) = customer_id else {
        return Ok(None);
    };
    let pricelist_id = CompanyPartner::for_company(company.id, customer_id)
        .await?
        .and_then(|row| row.pricelist_id);
    let Some(pricelist_id) = pricelist_id else {
        return Ok(None);
    };
    Pricelist::query()
        .filter(
            Pricelist::id.eq(pricelist_id)
                & Pricelist::active.eq(true)
                & Pricelist::currency.eq(company.currency.clone()),
        )
        .first()
        .await
}

/// What a pricelist rule gives, borrowed from its row.
#[derive(Debug, Clone, Copy)]
enum Gives<'a> {
    Fixed(&'a Decimal),
    Discount(&'a Decimal),
}

/// The terms of one rule the lookup reads: [`best_price`] works on these alone.
#[derive(Debug, Clone, Copy)]
struct Rule<'a> {
    id: i64,
    product_id: Option<i64>,
    min_quantity: &'a Decimal,
    gives: Gives<'a>,
    valid_from: Option<Date>,
    valid_to: Option<Date>,
}

impl<'a> Rule<'a> {
    /// The rule's terms; none for a row without the value its kind needs (the database refuses it).
    fn of(item: &'a PricelistItem) -> Option<Rule<'a>> {
        let gives = match item.kind {
            PricelistItemKind::Fixed => Gives::Fixed(item.fixed_price.as_ref()?),
            PricelistItemKind::Discount => Gives::Discount(item.discount.as_ref()?),
        };
        Some(Rule {
            id: item.id,
            product_id: item.product_id,
            min_quantity: &item.min_quantity,
            gives,
            valid_from: item.valid_from,
            valid_to: item.valid_to,
        })
    }

    fn applies(&self, quantity: &Decimal, date: Date) -> bool {
        self.min_quantity <= quantity
            && self.valid_from.is_none_or(|from| from <= date)
            && self.valid_to.is_none_or(|to| date <= to)
    }

    /// The price it gives, from `base` (the price used here) for a discount.
    fn price(&self, base: Option<&Decimal>) -> Option<Decimal> {
        match self.gives {
            Gives::Fixed(price) => Some(price.with_scale(PRICE_SCALE)),
            Gives::Discount(percent) => {
                let hundred = Decimal::from(100);
                base.map(|base| round_half_up(&(base * &(&hundred - percent) / &hundred), PRICE_SCALE))
            }
        }
    }
}

/// The price from the best rule that applies and gives one, with that rule's id. `rules` are the
/// pricelist's rules for one product and All products. Ranked: product rules first, then the
/// largest minimum quantity, then the latest start (a rule without one starts earliest), then the
/// newest (highest id).
fn best_price(rules: &[Rule<'_>], quantity: &Decimal, date: Date, base: Option<&Decimal>) -> Option<(Decimal, i64)> {
    let mut applying: Vec<&Rule<'_>> = rules.iter().filter(|rule| rule.applies(quantity, date)).collect();
    applying.sort_by(|a, b| {
        b.product_id
            .is_some()
            .cmp(&a.product_id.is_some())
            .then_with(|| b.min_quantity.cmp(a.min_quantity))
            .then_with(|| b.valid_from.cmp(&a.valid_from))
            .then_with(|| b.id.cmp(&a.id))
    });
    applying
        .into_iter()
        .find_map(|rule| rule.price(base).map(|price| (price, rule.id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(text: &str) -> Decimal {
        text.parse().expect("a number")
    }

    fn day(text: &str) -> Date {
        text.parse().expect("a date")
    }

    struct Owned {
        id: i64,
        product_id: Option<i64>,
        min_quantity: Decimal,
        fixed: Option<Decimal>,
        discount: Option<Decimal>,
        valid_from: Option<Date>,
        valid_to: Option<Date>,
    }

    impl Owned {
        fn fixed(id: i64, product_id: Option<i64>, price: &str) -> Owned {
            Owned {
                id,
                product_id,
                min_quantity: Decimal::default(),
                fixed: Some(number(price)),
                discount: None,
                valid_from: None,
                valid_to: None,
            }
        }

        fn discount(id: i64, product_id: Option<i64>, percent: &str) -> Owned {
            Owned {
                discount: Some(number(percent)),
                fixed: None,
                ..Owned::fixed(id, product_id, "0")
            }
        }

        fn min(mut self, quantity: &str) -> Owned {
            self.min_quantity = number(quantity);
            self
        }

        fn between(mut self, from: Option<&str>, to: Option<&str>) -> Owned {
            self.valid_from = from.map(day);
            self.valid_to = to.map(day);
            self
        }

        fn rule(&self) -> Rule<'_> {
            Rule {
                id: self.id,
                product_id: self.product_id,
                min_quantity: &self.min_quantity,
                gives: match (&self.fixed, &self.discount) {
                    (Some(price), _) => Gives::Fixed(price),
                    (None, Some(percent)) => Gives::Discount(percent),
                    (None, None) => unreachable!("a rule gives something"),
                },
                valid_from: self.valid_from,
                valid_to: self.valid_to,
            }
        }
    }

    fn best(owned: &[Owned], quantity: &str, date: &str, base: Option<&str>) -> Option<(String, i64)> {
        let rules: Vec<Rule<'_>> = owned.iter().map(Owned::rule).collect();
        let base = base.map(number);
        best_price(&rules, &number(quantity), day(date), base.as_ref()).map(|(price, id)| (price.to_string(), id))
    }

    const TODAY: &str = "2026-06-15";

    #[test]
    fn a_minimum_quantity_applies_from_that_quantity() {
        let rules = [Owned::fixed(1, Some(7), "9.5").min("10")];
        assert_eq!(best(&rules, "10", TODAY, None), Some(("9.5000".into(), 1)));
        assert_eq!(best(&rules, "9.999", TODAY, None), None);
    }

    #[test]
    fn dates_count_both_ends() {
        let rules = [Owned::fixed(1, None, "5").between(Some("2026-06-01"), Some("2026-06-15"))];
        assert_eq!(best(&rules, "1", "2026-06-01", None), Some(("5.0000".into(), 1)));
        assert_eq!(best(&rules, "1", "2026-06-15", None), Some(("5.0000".into(), 1)));
        assert_eq!(best(&rules, "1", "2026-05-31", None), None);
        assert_eq!(best(&rules, "1", "2026-06-16", None), None);
    }

    #[test]
    fn a_product_rule_beats_all_products_whatever_its_minimum() {
        let rules = [Owned::fixed(1, None, "1").min("100"), Owned::fixed(2, Some(7), "2")];
        assert_eq!(best(&rules, "100", TODAY, None), Some(("2.0000".into(), 2)));
    }

    #[test]
    fn then_the_largest_minimum_then_the_latest_start_then_the_newest() {
        let by_minimum = [
            Owned::fixed(1, None, "1").min("10"),
            Owned::fixed(2, None, "2").min("5"),
        ];
        assert_eq!(best(&by_minimum, "10", TODAY, None), Some(("1.0000".into(), 1)));

        let by_start = [
            Owned::fixed(1, None, "1").between(Some("2026-06-10"), None),
            Owned::fixed(2, None, "2").between(Some("2026-01-01"), None),
            Owned::fixed(3, None, "3"),
        ];
        assert_eq!(best(&by_start, "1", TODAY, None), Some(("1.0000".into(), 1)));

        let by_id = [
            Owned::fixed(4, None, "4"),
            Owned::fixed(9, None, "9"),
            Owned::fixed(5, None, "5"),
        ];
        assert_eq!(best(&by_id, "1", TODAY, None), Some(("9.0000".into(), 9)));
    }

    #[test]
    fn a_discount_comes_off_the_base_rounded_half_up_to_4_decimals() {
        let ten = [Owned::discount(1, None, "10")];
        assert_eq!(best(&ten, "1", TODAY, Some("12.50")), Some(("11.2500".into(), 1)));
        // 0.12345 rounds half up (half even would give 0.1234).
        let half = [Owned::discount(1, None, "50")];
        assert_eq!(best(&half, "1", TODAY, Some("0.2469")), Some(("0.1235".into(), 1)));
        let all = [Owned::discount(1, None, "100")];
        assert_eq!(best(&all, "1", TODAY, Some("12.5")), Some(("0.0000".into(), 1)));
    }

    #[test]
    fn a_sale_price_names_its_source_in_json() {
        let rule = SalePrice::Pricelist {
            price: number("9.5000"),
            pricelist_id: 3,
            rule_id: 8,
        };
        assert_eq!(
            serde_json::to_value(&rule).unwrap(),
            serde_json::json!({ "source": "pricelist", "price": "9.5000", "pricelistId": 3, "ruleId": 8 })
        );
        assert_eq!(
            serde_json::to_value(SalePrice::Shared {
                price: number("15.0000")
            })
            .unwrap(),
            serde_json::json!({ "source": "shared", "price": "15.0000" })
        );
        assert_eq!(
            serde_json::to_value(SalePrice::NoPrice).unwrap(),
            serde_json::json!({ "source": "none" })
        );
        assert_eq!(SalePrice::NoPrice.price(), None);
        assert_eq!(rule.price().map(ToString::to_string).as_deref(), Some("9.5000"));
    }

    #[test]
    fn a_discount_without_a_base_falls_to_the_next_rule() {
        let rules = [Owned::discount(1, Some(7), "10"), Owned::fixed(2, None, "8")];
        assert_eq!(best(&rules, "1", TODAY, None), Some(("8.0000".into(), 2)));
        assert_eq!(best(&rules[..1], "1", TODAY, None), None);
    }
}
