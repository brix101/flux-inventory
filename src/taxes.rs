//! Tax arithmetic (Sprint 17), shared by purchase orders and, from Sprint 19, quotations: a line's
//! untaxed amount, tax and total, and a document's totals with one breakdown row per tax.
//!
//! Each line is rounded half up to centavos once, then the document sums the rounded lines
//! (decided 2026-12-13). The server calculates every total; totals a client sends are never read.
//! `purchasing::totals` stays the no-tax entry point and gives the same results for untaxed lines.

use laravel::db;
use laravel::numeric::Decimal;

use crate::money::round_half_up;

/// The tax a line uses, as the line copies it: its rate in percent and whether the line's price
/// already includes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate<'a> {
    pub rate: &'a Decimal,
    pub included: bool,
}

/// One line's amounts, each with 2 decimals: `untaxed + tax = total` always.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineAmounts {
    pub untaxed: Decimal,
    pub tax: Decimal,
    /// With tax: what the line costs.
    pub total: Decimal,
}

/// A line's amounts from its quantity, unit price and tax (or none).
///
/// - No tax: untaxed = total = quantity × price, tax 0.
/// - Excluded: untaxed = quantity × price, then tax = untaxed × rate ÷ 100.
/// - Included: total = quantity × price, then tax = total × rate ÷ (100 + rate), untaxed = total − tax.
///
/// Each is rounded half up once (1 × 112.00 at 12% included is 100.00 + 12.00).
pub fn line_amounts(quantity: &Decimal, unit_price: &Decimal, tax: Option<Rate<'_>>) -> LineAmounts {
    let amount = round_half_up(&(quantity * unit_price), 2);
    let hundred = Decimal::from(100);
    match tax {
        None => LineAmounts {
            untaxed: amount.clone(),
            tax: Decimal::default().with_scale(2),
            total: amount,
        },
        Some(Rate { rate, included: false }) => {
            let tax = round_half_up(&(&amount * rate / &hundred), 2);
            LineAmounts {
                total: (&amount + &tax).with_scale(2),
                untaxed: amount,
                tax,
            }
        }
        Some(Rate { rate, included: true }) => {
            let tax = round_half_up(&(&amount * rate / &(&hundred + rate)), 2);
            LineAmounts {
                untaxed: (&amount - &tax).with_scale(2),
                tax,
                total: amount,
            }
        }
    }
}

/// A tax as a document line uses it: the tax's id and name, and the rate and included flag the
/// line copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineTax {
    pub id: i64,
    pub name: String,
    pub rate: Decimal,
    pub included: bool,
}

/// One line for [`totals`]: its quantity, unit price and tax (or none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxedLine {
    pub quantity: Decimal,
    pub unit_price: Decimal,
    pub tax: Option<LineTax>,
}

/// One row of a document's tax breakdown ("VAT 12%: 120.00"): the sum of the rounded tax of the
/// lines using that tax.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxAmount {
    pub tax_id: i64,
    pub name: String,
    pub rate: Decimal,
    pub amount: Decimal,
}

/// A document's totals, each with 2 decimals: the sums of the rounded lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Totals {
    /// Each line's amounts, in the lines' order: what the lines store.
    pub lines: Vec<LineAmounts>,
    pub untaxed: Decimal,
    pub tax: Decimal,
    pub total: Decimal,
    /// One row per tax, in the order of each tax's first line; its amounts add up to `tax`.
    pub breakdown: Vec<TaxAmount>,
}

/// The totals of a document's lines: each line through [`line_amounts`], then the rounded lines
/// summed (three lines of 0.335 tax are 0.34 × 3 = 1.02, not 1.01).
pub fn totals(lines: &[TaxedLine]) -> Totals {
    let zero = Decimal::default().with_scale(2);
    let mut breakdown: Vec<TaxAmount> = Vec::new();
    let mut amounts = Vec::with_capacity(lines.len());
    let (mut untaxed, mut tax, mut total) = (zero.clone(), zero.clone(), zero.clone());
    for line in lines {
        let rate = line.tax.as_ref().map(|tax| Rate {
            rate: &tax.rate,
            included: tax.included,
        });
        let line_amounts = line_amounts(&line.quantity, &line.unit_price, rate);
        untaxed = &untaxed + &line_amounts.untaxed;
        tax = &tax + &line_amounts.tax;
        total = &total + &line_amounts.total;
        if let Some(line_tax) = &line.tax {
            match breakdown.iter_mut().find(|row| row.tax_id == line_tax.id) {
                Some(row) => row.amount = (&row.amount + &line_amounts.tax).with_scale(2),
                None => breakdown.push(TaxAmount {
                    tax_id: line_tax.id,
                    name: line_tax.name.clone(),
                    rate: line_tax.rate.clone(),
                    amount: line_amounts.tax.clone(),
                }),
            }
        }
        amounts.push(line_amounts);
    }
    Totals {
        lines: amounts,
        untaxed: untaxed.with_scale(2),
        tax: tax.with_scale(2),
        total: total.with_scale(2),
        breakdown,
    }
}

/// The taxes migration's backfill: every PO line without a tax gets `line_untaxed = line_total`
/// and `line_tax = 0`, and every PO without a taxed line a `tax_total` of 0, so existing POs keep
/// their totals. Raw SQL with no history, since no value people see changes; `updated_at` is left
/// alone so no open page turns stale. Runs on the migration's transaction; running it again
/// changes nothing, and lines and POs that already carry a tax are left as they are.
///
/// For the migration and its tests only: never call it from app code.
pub async fn backfill_purchase_orders(tx: &mut db::AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("update purchase_order_lines set line_untaxed = line_total, line_tax = 0 where tax_id is null")
        .statement()
        .await?;
    tx.query(
        "update purchase_orders set tax_total = 0 where not exists (select 1 from purchase_order_lines l \
         where l.purchase_order_id = purchase_orders.id and l.tax_id is not null)",
    )
    .statement()
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        text.parse().expect("a decimal")
    }

    fn amounts(untaxed: &str, tax: &str, total: &str) -> LineAmounts {
        LineAmounts {
            untaxed: d(untaxed),
            tax: d(tax),
            total: d(total),
        }
    }

    fn line(quantity: &str, unit_price: &str, tax: Option<&LineTax>) -> TaxedLine {
        TaxedLine {
            quantity: d(quantity),
            unit_price: d(unit_price),
            tax: tax.cloned(),
        }
    }

    fn tax(id: i64, name: &str, rate: &str, included: bool) -> LineTax {
        LineTax {
            id,
            name: name.to_owned(),
            rate: d(rate),
            included,
        }
    }

    fn texts(amounts: &LineAmounts) -> [String; 3] {
        [&amounts.untaxed, &amounts.tax, &amounts.total].map(ToString::to_string)
    }

    #[test]
    fn an_excluded_tax_is_added_to_the_price() {
        let twelve = d("12");
        let line = line_amounts(
            &d("1"),
            &d("100.00"),
            Some(Rate {
                rate: &twelve,
                included: false,
            }),
        );
        assert_eq!(line, amounts("100.00", "12.00", "112.00"));
        assert_eq!(texts(&line), ["100.00", "12.00", "112.00"]);
    }

    #[test]
    fn an_included_tax_is_taken_out_of_the_price() {
        let twelve = d("12.00");
        let line = line_amounts(
            &d("1"),
            &d("112.00"),
            Some(Rate {
                rate: &twelve,
                included: true,
            }),
        );
        assert_eq!(texts(&line), ["100.00", "12.00", "112.00"]);

        // 100.00 with 12% inside: 10.714… rounds to 10.71, the rest is untaxed.
        let line = line_amounts(
            &d("1"),
            &d("100"),
            Some(Rate {
                rate: &twelve,
                included: true,
            }),
        );
        assert_eq!(texts(&line), ["89.29", "10.71", "100.00"]);
    }

    #[test]
    fn each_line_rounds_its_tax_half_up_once() {
        // 6.70 at 5% is 0.335 of tax: 0.34 a line, so three lines are 1.02, not 1.01.
        let five = tax(1, "VAT 5%", "5", false);
        let lines = vec![line("1", "6.70", Some(&five)); 3];
        let totals = totals(&lines);
        for amounts in &totals.lines {
            assert_eq!(texts(amounts), ["6.70", "0.34", "7.04"]);
        }
        assert_eq!(totals.untaxed.to_string(), "20.10");
        assert_eq!(totals.tax.to_string(), "1.02");
        assert_eq!(totals.total.to_string(), "21.12");

        // The line amount itself rounds once too: 3 × 0.3333 = 0.9999 is 1.00 before the tax.
        let line = line_amounts(
            &d("3"),
            &d("0.3333"),
            Some(Rate {
                rate: &d("12"),
                included: false,
            }),
        );
        assert_eq!(texts(&line), ["1.00", "0.12", "1.12"]);
    }

    #[test]
    fn two_rates_give_two_breakdown_rows_that_add_up() {
        let vat = tax(7, "VAT 12%", "12", false);
        let reduced = tax(3, "VAT 5%", "5", false);
        let included = tax(9, "VAT 12% incl.", "12", true);
        let totals = totals(&[
            line("2", "50", Some(&vat)),
            line("1", "6.70", Some(&reduced)),
            line("1", "25", Some(&vat)),
            line("1", "10", None),
            line("1", "112", Some(&included)),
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
                (7, "VAT 12%", "12".to_owned(), "15.00".to_owned()),
                (3, "VAT 5%", "5".to_owned(), "0.34".to_owned()),
                (9, "VAT 12% incl.", "12".to_owned(), "12.00".to_owned()),
            ]
        );
        let summed = totals
            .breakdown
            .iter()
            .fold(Decimal::default(), |sum, row| &sum + &row.amount);
        assert_eq!(summed, totals.tax);
        assert_eq!(totals.tax.to_string(), "27.34");
        assert_eq!(totals.untaxed.to_string(), "241.70");
        assert_eq!(totals.total.to_string(), "269.04");
        assert_eq!(&totals.untaxed + &totals.tax, totals.total);
    }

    #[test]
    fn a_zero_rate_tax_adds_nothing_but_has_its_row() {
        let exempt = tax(2, "VAT exempt", "0", false);
        let totals = totals(&[line("4", "12.50", Some(&exempt))]);
        assert_eq!(texts(&totals.lines[0]), ["50.00", "0.00", "50.00"]);
        assert_eq!(totals.breakdown.len(), 1);
        assert_eq!(totals.breakdown[0].amount.to_string(), "0.00");

        let included = line_amounts(
            &d("1"),
            &d("50"),
            Some(Rate {
                rate: &d("0"),
                included: true,
            }),
        );
        assert_eq!(texts(&included), ["50.00", "0.00", "50.00"]);
    }

    #[test]
    fn no_tax_leaves_the_untaxed_amount_as_the_total() {
        let line = line_amounts(&d("3"), &d("0.3333"), None);
        assert_eq!(texts(&line), ["1.00", "0.00", "1.00"]);

        let totals = totals(&[line_of("0.5", "0.67"), line_of("0.5", "0.67")]);
        assert_eq!(totals.untaxed.to_string(), "0.68");
        assert_eq!(totals.tax.to_string(), "0.00");
        assert_eq!(totals.total.to_string(), "0.68");
        assert!(totals.breakdown.is_empty());

        let empty = super::totals(&[]);
        assert_eq!(texts(&amounts_of(&empty)), ["0.00", "0.00", "0.00"]);
    }

    fn line_of(quantity: &str, unit_price: &str) -> TaxedLine {
        line(quantity, unit_price, None)
    }

    fn amounts_of(totals: &Totals) -> LineAmounts {
        LineAmounts {
            untaxed: totals.untaxed.clone(),
            tax: totals.tax.clone(),
            total: totals.total.clone(),
        }
    }

    #[test]
    fn untaxed_lines_total_as_purchasing_totals_does() {
        let lines = [("3", "0.3333"), ("0.5", "0.67"), ("12", "250.0001"), ("1", "0")];
        let parsed: Vec<(Decimal, Decimal)> = lines.iter().map(|(q, p)| (d(q), d(p))).collect();
        let before = crate::purchasing::totals(parsed.iter().map(|(q, p)| (q, p)));
        let after = totals(
            &parsed
                .iter()
                .map(|(quantity, unit_price)| TaxedLine {
                    quantity: quantity.clone(),
                    unit_price: unit_price.clone(),
                    tax: None,
                })
                .collect::<Vec<_>>(),
        );
        assert_eq!(after.untaxed, before.untaxed_total);
        assert_eq!(after.total, before.total);
        assert_eq!(after.total.to_string(), before.total.to_string());
        let line_totals: Vec<Decimal> = after.lines.iter().map(|line| line.total.clone()).collect();
        assert_eq!(line_totals, before.lines);
    }
}
