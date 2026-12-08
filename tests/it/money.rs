use app::money::round_half_up;
use laravel::numeric::Decimal;

fn rounded(value: &str, scale: i64) -> String {
    round_half_up(&value.parse::<Decimal>().expect("a decimal"), scale).to_string()
}

#[test]
fn halves_round_away_from_zero() {
    assert_eq!(rounded("2.345", 2), "2.35");
    assert_eq!(rounded("2.355", 2), "2.36");
    assert_eq!(rounded("0.125", 2), "0.13", "half-even would give 0.12");
    assert_eq!(rounded("-2.345", 2), "-2.35");
    assert_eq!(rounded("0.00005", 4), "0.0001");
    assert_eq!(rounded("2.5", 0), "3");
    assert_eq!(rounded("3.5", 0), "4");
}

#[test]
fn below_and_above_a_half_round_to_the_nearest() {
    assert_eq!(rounded("2.3449", 2), "2.34");
    assert_eq!(rounded("2.3451", 2), "2.35");
    assert_eq!(rounded("-2.3449", 2), "-2.34");
    assert_eq!(rounded("1.23456", 4), "1.2346");
    assert_eq!(rounded("0.004", 2), "0.00");
}

#[test]
fn the_result_has_exactly_the_scale() {
    assert_eq!(rounded("12.5", 4), "12.5000");
    assert_eq!(rounded("7", 2), "7.00");
    assert_eq!(rounded("9.999", 2), "10.00");
    assert_eq!(rounded("0", 3), "0.000");
}
