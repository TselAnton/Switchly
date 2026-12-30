use switchly_rules::timing::*;
#[test]
fn compare_percentiles_not_pairs() {
    let a = [10, 11, 12, 50];
    let b = [5, 15, 100, 100];
    assert_eq!(difference(a, b), [-5, 4, 88, 50]);
}
