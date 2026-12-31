use switchly_rules::clipboard::*;
#[test]
fn directions_and_active_gate() {
    for a in 0..4 {
        for b in 0..4 {
            let d = effective(a, b, true);
            assert_eq!(d.send, a <= 1 && matches!(b, 0 | 2));
            assert_eq!(d.receive, b <= 1 && matches!(a, 0 | 2));
            assert_eq!(d.send, effective(b, a, true).receive);
            assert_eq!(effective(a, b, false), Direction::default());
        }
    }
}
#[test]
fn sequence_forgets_old_values() {
    let mut w = Watch::default();
    assert!(!w.changed(1, 10));
    assert!(!w.changed(1, 10));
    assert!(w.changed(1, 11));
    w.applied(12);
    assert!(!w.changed(1, 12));
    assert!(!w.changed(2, 13));
    assert!(w.changed(2, 14));
    assert!(!w.changed(3, 14));
}
#[test]
fn missing_sequence_never_replays_old_data_after_unlock() {
    let mut w = Watch::default();
    for (generation, baseline) in [(1, 0), (2, 10)] {
        w.begin(generation, baseline);
        assert!(!w.changed(generation, 0));
        assert!(!w.changed(generation, 10));
        assert!(!w.changed(generation, 0));
        assert!(!w.changed(generation, 10));
        assert!(w.changed(generation, 11));
    }
}
#[test]
fn bounded_unicode_and_rgba() {
    assert!(valid(0, 0, "Привет\n🌍".as_bytes()));
    assert!(!valid(0, 0, b"file\0"));
    assert!(valid(2, 3, &[0; 24]));
    assert!(!valid(2, 3, &[0; 23]));
    assert!(!valid(u32::MAX, 3, &[0; 24]));
}
