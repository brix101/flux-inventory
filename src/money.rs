//! Exact decimal arithmetic for amounts, prices and quantities.

use laravel::numeric::Decimal;

/// Rounds to `scale` decimals, halves away from zero (2.345 → 2.35, -2.345 → -2.35), and returns
/// the value with exactly that scale. `Decimal::round` rounds halves to even, which the business
/// rules don't use.
pub fn round_half_up(value: &Decimal, scale: i64) -> Decimal {
    if value.fractional_digit_count() <= scale {
        return value.with_scale(scale);
    }
    let zeros = usize::try_from(scale).expect("a scale of 0 or more");
    let half: Decimal = format!("0.{}5", "0".repeat(zeros)).parse().expect("a half step");
    let nudged = if *value < Decimal::default() {
        value - half
    } else {
        value + half
    };
    // `with_scale` drops the digits past the scale, toward zero.
    nudged.with_scale(scale)
}

/// A price or cost as history entries show it, whatever scale it was saved with: at least 2
/// decimals, more only when they matter ("12.50", "0.1235").
pub fn price_text(price: &Decimal) -> String {
    let price = price.normalized();
    if price.fractional_digit_count() < 2 {
        price.with_scale(2).to_string()
    } else {
        price.to_string()
    }
}

/// An amount as history entries and reasons show it: rounded half up to 2 decimals, with
/// thousands separators ("50,000.00", "-1,234.50"). No currency: the reader's company's.
pub fn amount_text(amount: &Decimal) -> String {
    let text = round_half_up(amount, 2).to_string();
    let (sign, digits) = text.strip_prefix('-').map_or(("", text.as_str()), |rest| ("-", rest));
    let (whole, cents) = digits.split_once('.').unwrap_or((digits, "00"));
    let mut grouped = String::with_capacity(whole.len() + whole.len() / 3);
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    format!("{sign}{grouped}.{cents}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    #[test]
    fn amounts_read_with_thousands_separators() {
        assert_eq!(amount_text(&d("50000")), "50,000.00");
        assert_eq!(amount_text(&d("1000000.5")), "1,000,000.50");
        assert_eq!(amount_text(&d("999.995")), "1,000.00");
        assert_eq!(amount_text(&d("0")), "0.00");
        assert_eq!(amount_text(&d("123")), "123.00");
        assert_eq!(amount_text(&d("-1234.5")), "-1,234.50");
    }

    #[test]
    fn prices_keep_the_decimals_that_matter() {
        assert_eq!(price_text(&d("12.5000")), "12.50");
        assert_eq!(price_text(&d("0.1235")), "0.1235");
        assert_eq!(price_text(&d("250")), "250.00");
    }
}
