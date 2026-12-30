use switchly_rules::timing::Series;
#[test]
fn nearest_rank_includes_outliers_and_handles_empty() {
    let mut s = Series::default();
    assert_eq!(s.summary(), None);
    s.record(10000);
    assert_eq!(s.summary(), Some([10000; 4]));
    for i in (1..100).rev() {
        s.record(i);
    }
    assert_eq!(s.summary(), Some([50, 95, 99, 10000]));
}
#[test]
fn bounded_samples() {
    let mut s = Series::default();
    for _ in 0..100_000 {
        s.record(0)
    }
    assert_eq!(s.len(), 65536);
    assert_eq!(s.summary(), Some([0; 4]));
}
