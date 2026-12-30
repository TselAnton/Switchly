use switchly::monitors::enumerate;
#[test]
fn active_windows_displays_have_unique_ids_and_geometry() {
    let screens = enumerate();
    assert!(!screens.is_empty());
    for (i, d) in screens.iter().enumerate() {
        assert!(d.rect.w > 0 && d.rect.h > 0 && d.dpi > 0 && d.rotation < 4);
        assert!(!d.id.is_empty() && screens[..i].iter().all(|s| s.id != d.id));
    }
    assert_eq!(screens, enumerate());
}
