//! Sprint 17 slice C1, taxes core, edge cases added by the tester: the line arithmetic at its
//! edges (included at 100%, tiny prices, the largest quantities and prices, half up rather than
//! half even, many lines, two taxes at one rate), the database refusing negative amounts and the
//! new columns being filled, the backfill on an empty database, defaults kept per company, and a
//! product's default taxes never pointing at another company's tax.

use crate::support::{po_line, po_lines, product, purchase_order, supplier, tax, two_companies};
use app::audit;
use app::models::{AuditLog, Company, CompanyProduct, PurchaseOrder, PurchaseOrderLine, Tax, UnitCategory};
use app::taxes::{self, LineAmounts, LineTax, Rate, TaxedLine};
use laravel::db;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

fn texts(amounts: &LineAmounts) -> [String; 3] {
    [&amounts.untaxed, &amounts.tax, &amounts.total].map(ToString::to_string)
}

fn amounts(quantity: &str, price: &str, rate: Option<(&str, bool)>) -> [String; 3] {
    let rate_value = rate.map(|(rate, _)| d(rate));
    let tax = rate
        .zip(rate_value.as_ref())
        .map(|((_, included), rate)| Rate { rate, included });
    texts(&taxes::line_amounts(&d(quantity), &d(price), tax))
}

fn line_tax(id: i64, name: &str, rate: &str, included: bool) -> LineTax {
    LineTax {
        id,
        name: name.to_owned(),
        rate: d(rate),
        included,
    }
}

fn line(quantity: &str, price: &str, tax: Option<&LineTax>) -> TaxedLine {
    TaxedLine {
        quantity: d(quantity),
        unit_price: d(price),
        tax: tax.cloned(),
    }
}

fn check_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_check_violation(&error))
}

fn key_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_foreign_key_violation(&error))
}

// ---------------------------------------------------------------------------------------------
// Line arithmetic
// ---------------------------------------------------------------------------------------------

#[test]
fn a_tax_of_100_percent() {
    // Excluded: the tax doubles the line.
    assert_eq!(amounts("1", "50", Some(("100", false))), ["50.00", "50.00", "100.00"]);
    assert_eq!(amounts("1", "0.01", Some(("100", false))), ["0.01", "0.01", "0.02"]);
    // Included: half of the price is tax, rounded half up, the rest untaxed.
    assert_eq!(amounts("1", "200", Some(("100", true))), ["100.00", "100.00", "200.00"]);
    assert_eq!(amounts("1", "0.01", Some(("100", true))), ["0.00", "0.01", "0.01"]);
    assert_eq!(amounts("1", "0.03", Some(("100", true))), ["0.01", "0.02", "0.03"]);
}

#[test]
fn tiny_prices_round_to_centavos_once() {
    assert_eq!(amounts("1", "0.0001", None), ["0.00", "0.00", "0.00"]);
    assert_eq!(amounts("1", "0.0001", Some(("12", false))), ["0.00", "0.00", "0.00"]);
    assert_eq!(amounts("1", "0.0001", Some(("12", true))), ["0.00", "0.00", "0.00"]);
    assert_eq!(
        amounts("0.001", "0.0001", Some(("100", false))),
        ["0.00", "0.00", "0.00"]
    );
    // 0.0049 stays 0.00, 0.005 becomes 0.01.
    assert_eq!(amounts("1", "0.0049", None), ["0.00", "0.00", "0.00"]);
    assert_eq!(amounts("1", "0.005", None), ["0.01", "0.00", "0.01"]);
    // The tax rounds from the rounded line: 0.01 at 12% is 0.0012, so no tax.
    assert_eq!(amounts("1", "0.005", Some(("12", false))), ["0.01", "0.00", "0.01"]);
    // 0.04 at 12.5% is 0.005 of tax: one centavo.
    assert_eq!(amounts("1", "0.04", Some(("12.5", false))), ["0.04", "0.01", "0.05"]);
}

#[test]
fn halves_round_up_never_to_even() {
    // Half even would give 0.12, 0.32, 0.02, 0.00.
    assert_eq!(amounts("1", "0.125", None), ["0.13", "0.00", "0.13"]);
    assert_eq!(amounts("1", "6.50", Some(("5", false))), ["6.50", "0.33", "6.83"]);
    assert_eq!(amounts("1", "0.05", Some(("100", true))), ["0.02", "0.03", "0.05"]);
    assert_eq!(amounts("0.5", "0.01", None), ["0.01", "0.00", "0.01"]);
    // Excluded 2.5% of 0.20 is 0.005: 0.01.
    assert_eq!(amounts("1", "0.20", Some(("2.5", false))), ["0.20", "0.01", "0.21"]);
}

#[test]
fn the_largest_quantities_and_prices_stay_exact() {
    // The columns' limits: a quantity of NUMERIC(14,3) and a unit price of NUMERIC(14,4).
    let (quantity, price) = ("99999999999.999", "9999999999.9999");
    assert_eq!(
        amounts(quantity, price, None),
        ["999999999999980000000.00", "0.00", "999999999999980000000.00"]
    );
    assert_eq!(
        amounts(quantity, price, Some(("12", false))),
        [
            "999999999999980000000.00",
            "119999999999997600000.00",
            "1119999999999977600000.00"
        ]
    );
    assert_eq!(
        amounts(quantity, price, Some(("12", true))),
        [
            "892857142857125000000.00",
            "107142857142855000000.00",
            "999999999999980000000.00"
        ]
    );
    // A line just inside NUMERIC(14,2) before tax: 12.5% excluded takes the total past the
    // column's 999,999,999,999.99 (the PO save in slice C4 must refuse it, not hit a 500).
    assert_eq!(
        amounts("99999999.999", "9999.9999", Some(("12.5", false))),
        ["999999989990.00", "124999998748.75", "1124999988738.75"]
    );
    assert_eq!(
        amounts("99999999.999", "9999.9999", Some(("12.5", true))),
        ["888888879991.11", "111111109998.89", "999999989990.00"]
    );
}

#[test]
fn amounts_are_never_negative_and_always_add_up() {
    let quantities = ["0", "0.001", "0.5", "1", "3", "7.777", "1000"];
    let prices = ["0", "0.0001", "0.005", "0.01", "0.3333", "6.70", "112", "9999.9999"];
    let rates = ["0", "0.01", "5", "12", "12.5", "33.33", "99.99", "100"];
    let zero = Decimal::default();
    for quantity in quantities {
        for price in prices {
            for rate in rates {
                for included in [false, true] {
                    let rate_value = d(rate);
                    let line = taxes::line_amounts(
                        &d(quantity),
                        &d(price),
                        Some(Rate {
                            rate: &rate_value,
                            included,
                        }),
                    );
                    let case = format!("{quantity} × {price} at {rate}% included {included}");
                    assert!(line.untaxed >= zero, "{case}: untaxed {}", line.untaxed);
                    assert!(line.tax >= zero, "{case}: tax {}", line.tax);
                    assert_eq!(&line.untaxed + &line.tax, line.total, "{case}");
                    for amount in [&line.untaxed, &line.tax, &line.total] {
                        assert_eq!(amount.fractional_digit_count(), 2, "{case}: {amount}");
                    }
                    assert!(line.tax <= line.total, "{case}");
                }
            }
        }
    }
}

#[test]
fn many_lines_sum_their_rounded_amounts() {
    let five = line_tax(1, "VAT 5%", "5", false);
    let included = line_tax(2, "VAT 12% incl.", "12", true);
    // 200 lines of 6.70 at 5% (0.335 → 0.34 each), 200 of 1.00 with 12% inside (0.107… → 0.11).
    let mut lines = vec![line("1", "6.70", Some(&five)); 200];
    lines.extend(vec![line("1", "1", Some(&included)); 200]);
    lines.extend(vec![line("0.5", "0.67", None); 100]);
    let totals = taxes::totals(&lines);

    assert_eq!(totals.lines.len(), 500);
    // 200 × 6.70 + 200 × 0.89 + 100 × 0.34, tax 200 × 0.34 + 200 × 0.11.
    assert_eq!(totals.untaxed.to_string(), "1552.00");
    assert_eq!(totals.tax.to_string(), "90.00");
    assert_eq!(totals.total.to_string(), "1642.00");
    let rows: Vec<(i64, String)> = totals
        .breakdown
        .iter()
        .map(|row| (row.tax_id, row.amount.to_string()))
        .collect();
    assert_eq!(rows, [(1, "68.00".to_owned()), (2, "22.00".to_owned())]);
    // The totals are the sums of the stored line amounts, not of the unrounded ones.
    let sum = |pick: fn(&LineAmounts) -> &Decimal| {
        totals
            .lines
            .iter()
            .fold(Decimal::default(), |sum, line| &sum + pick(line))
    };
    assert_eq!(sum(|line| &line.untaxed), totals.untaxed);
    assert_eq!(sum(|line| &line.tax), totals.tax);
    assert_eq!(sum(|line| &line.total), totals.total);
}

#[test]
fn two_taxes_with_one_rate_keep_their_own_rows() {
    let vat = line_tax(4, "VAT 12%", "12", false);
    let vat_goods = line_tax(2, "VAT 12% goods", "12", false);
    let vat_incl = line_tax(6, "VAT 12% incl.", "12", true);
    let totals = taxes::totals(&[
        line("1", "100", Some(&vat)),
        line("1", "50", Some(&vat_goods)),
        line("1", "112", Some(&vat_incl)),
        line("1", "25", Some(&vat)),
    ]);
    let rows: Vec<(i64, &str, String, String)> = totals
        .breakdown
        .iter()
        .map(|row| {
            (
                row.tax_id,
                row.name.as_str(),
                row.rate.to_string(),
                row.amount.to_string(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (4, "VAT 12%", "12".to_owned(), "15.00".to_owned()),
            (2, "VAT 12% goods", "12".to_owned(), "6.00".to_owned()),
            (6, "VAT 12% incl.", "12".to_owned(), "12.00".to_owned()),
        ]
    );
    assert_eq!(totals.tax.to_string(), "33.00");

    // Two taxes with the same name and rate but different ids still split (only the id groups).
    let twin = line_tax(9, "VAT 12%", "12", false);
    let totals = taxes::totals(&[line("1", "100", Some(&vat)), line("1", "100", Some(&twin))]);
    assert_eq!(totals.breakdown.len(), 2);
    assert_eq!(
        totals.breakdown.iter().map(|row| row.tax_id).collect::<Vec<_>>(),
        [4, 9]
    );
}

#[test]
fn totals_with_no_lines_are_zero_with_no_rows() {
    let totals = taxes::totals(&[]);
    assert!(totals.lines.is_empty());
    assert!(totals.breakdown.is_empty());
    for amount in [&totals.untaxed, &totals.tax, &totals.total] {
        assert_eq!(amount.to_string(), "0.00");
    }
    // Lines of nothing: zero amounts, but a tax used still gets its (zero) row.
    let vat = line_tax(1, "VAT 12%", "12", false);
    let totals = taxes::totals(&[line("0", "100", Some(&vat)), line("5", "0", None)]);
    assert_eq!(totals.total.to_string(), "0.00");
    assert_eq!(totals.breakdown.len(), 1);
    assert_eq!(totals.breakdown[0].amount.to_string(), "0.00");
}

// ---------------------------------------------------------------------------------------------
// The columns and the backfill
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_new_amount_columns_are_filled_and_never_negative(_app: Application) -> laravel::Result<()> {
    let nullable = db::query!(
        "SELECT table_name || '.' || column_name || ' ' || is_nullable || ' ' || coalesce(column_default, '-') \
         FROM information_schema.columns \
         WHERE (table_name = 'purchase_order_lines' AND column_name IN ('line_untaxed', 'line_tax')) \
            OR (table_name = 'purchase_orders' AND column_name = 'tax_total') \
         ORDER BY table_name, column_name"
    )
    .select_as::<String>()
    .await?;
    assert_eq!(nullable.len(), 3, "{nullable:?}");
    for column in &nullable {
        assert!(column.contains(" NO "), "nullable after the backfill: {column}");
        assert!(column.contains(" 0"), "no default 0: {column}");
    }

    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "10")]).await?;
    let line = po_lines(&order).await?.remove(0);

    for value in ["-0.01", "-1"] {
        let negative = d(value);
        let mut untaxed = PurchaseOrderLine::find_or_fail(line.id).await?;
        assert!(check_violation(
            audit::transaction(async || update!(untaxed {
                line_untaxed: negative.clone()
            })
            .await)
            .await
        ));
        let mut taxed = PurchaseOrderLine::find_or_fail(line.id).await?;
        assert!(check_violation(
            audit::transaction(async || update!(taxed {
                line_tax: negative.clone()
            })
            .await)
            .await
        ));
        let mut po = PurchaseOrder::find_or_fail(order.id).await?;
        assert!(check_violation(
            audit::transaction(async || update!(po {
                tax_total: negative.clone()
            })
            .await)
            .await
        ));
    }
    // A null is refused too, so nothing reads a missing amount.
    let id = line.id;
    assert!(
        db::query!("update purchase_order_lines set line_tax = null where id = {id}")
            .statement()
            .await
            .is_err()
    );

    Ok(())
}

#[laravel::test]
async fn the_backfill_on_an_empty_database_does_nothing(_app: Application) -> laravel::Result<()> {
    assert_eq!(PurchaseOrder::query().count().await?, 0);
    let history = AuditLog::query().count().await?;

    let mut tx = db::begin().await?;
    taxes::backfill_purchase_orders(&mut tx).await?;
    taxes::backfill_purchase_orders(&mut tx).await?;
    tx.commit().await?;

    assert_eq!(PurchaseOrder::query().count().await?, 0);
    assert_eq!(PurchaseOrderLine::query().count().await?, 0);
    assert_eq!(AuditLog::query().count().await?, history);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Defaults per company and product taxes across companies
// ---------------------------------------------------------------------------------------------

async fn make_default(tax: &Tax, sales: bool, purchases: bool) -> laravel::Result<Tax> {
    let mut tax = Tax::find_or_fail(tax.id).await?;
    audit::transaction(async || {
        update!(tax {
            default_sales: sales,
            default_purchases: purchases,
        })
        .await
    })
    .await?;
    Ok(tax)
}

#[laravel::test]
async fn each_company_keeps_its_own_defaults(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let gamma = create!(Company::factory() { name: "Gamma", code: "gamma" }).await?;
    let alpha_vat = tax(&s.alpha, "VAT 12%", "12", false).await?;
    let beta_vat = tax(&s.beta, "VAT 12%", "12", false).await?;
    let gamma_vat = tax(&gamma, "VAT 12%", "12", false).await?;

    // Every company may have its default for sales and for purchases at once.
    make_default(&alpha_vat, true, true).await?;
    make_default(&beta_vat, true, true).await?;
    make_default(&gamma_vat, false, true).await?;
    // Beta's and Gamma's checks never look at Alpha's defaults.
    Tax::ensure_unique(gamma.id, "VAT 5%", true, false, None).await?;
    assert!(
        Tax::ensure_unique(s.beta.id, "VAT 5%", true, false, None)
            .await
            .is_err()
    );
    // Excluding another company's tax id doesn't open a slot in this one.
    assert!(
        Tax::ensure_unique(s.beta.id, "VAT 5%", false, true, Some(alpha_vat.id))
            .await
            .is_err()
    );

    // Moving Alpha's default leaves Beta's alone.
    make_default(&alpha_vat, false, false).await?;
    let alpha_five = tax(&s.alpha, "VAT 5%", "5", false).await?;
    make_default(&alpha_five, true, true).await?;
    let defaults: Vec<(i64, String)> = Tax::query()
        .filter(Tax::default_purchases.eq(true))
        .order_by(Tax::company_id)
        .get()
        .await?
        .into_iter()
        .map(|tax| (tax.company_id, tax.name))
        .collect();
    assert_eq!(
        defaults,
        [
            (s.alpha.id, "VAT 5%".to_owned()),
            (s.beta.id, "VAT 12%".to_owned()),
            (gamma.id, "VAT 12%".to_owned()),
        ]
    );
    // Archiving Alpha's old default (no longer one) is fine; Beta's still is a default.
    let mut old = Tax::find_or_fail(alpha_vat.id).await?;
    audit::transaction(async || update!(old { active: false }).await).await?;
    let mut beta_default = Tax::find_or_fail(beta_vat.id).await?;
    assert!(check_violation(
        audit::transaction(async || update!(beta_default { active: false }).await).await
    ));

    Ok(())
}

#[laravel::test]
async fn a_products_settings_never_take_another_companys_tax(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let alpha_vat = tax(&s.alpha, "VAT 12%", "12", false).await?;
    let beta_vat = tax(&s.beta, "VAT 12%", "12", false).await?;
    let settings = audit::transaction(async || {
        create!(CompanyProduct {
            company_id: s.alpha.id,
            product_id: bolt.id,
            unit_category_id: UnitCategory::COUNT,
        })
        .await
    })
    .await?;
    let history = AuditLog::query().count().await?;

    // Changing an existing row to Beta's tax, in either column, or to a tax that doesn't exist.
    for (sales, purchase) in [
        (Some(beta_vat.id), None),
        (None, Some(beta_vat.id)),
        (Some(alpha_vat.id), Some(beta_vat.id)),
        (Some(beta_vat.id + 1000), None),
        (None, Some(beta_vat.id + 1000)),
    ] {
        let mut row = CompanyProduct::find_or_fail(settings.id).await?;
        assert!(
            key_violation(
                audit::transaction(async || {
                    update!(row {
                        sales_tax_id: sales,
                        purchase_tax_id: purchase,
                    })
                    .await
                })
                .await
            ),
            "sales {sales:?}, purchase {purchase:?}"
        );
    }
    assert_eq!(AuditLog::query().count().await?, history, "a refused save left history");
    let fresh = CompanyProduct::find_or_fail(settings.id).await?;
    assert_eq!((fresh.sales_tax_id, fresh.purchase_tax_id), (None, None));

    // A raw write can't sneak it past the keys either.
    let (id, beta_tax) = (settings.id, beta_vat.id);
    assert!(key_violation(
        db::query!("update company_products set purchase_tax_id = {beta_tax} where id = {id}")
            .statement()
            .await
    ));
    assert!(key_violation(
        db::query!("update company_products set sales_tax_id = {beta_tax} where id = {id}")
            .statement()
            .await
    ));

    // Its own tax is fine in both.
    let mut row = CompanyProduct::find_or_fail(settings.id).await?;
    audit::transaction(async || {
        update!(row {
            sales_tax_id: Some(alpha_vat.id),
            purchase_tax_id: Some(alpha_vat.id),
        })
        .await
    })
    .await?;

    Ok(())
}
