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
