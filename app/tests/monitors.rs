use switchly::monitors::enumerate;

#[test]
fn windows_inventory_matches_legacy_preset_ids_and_modes_on_repeat() {
    use switchly::monitors::inventory;
    let old = enumerate();
    assert!(!old.is_empty());
    for _ in 0..2 {
        let snapshot = inventory().expect("read-only Windows inventory");
        assert_eq!(snapshot.active.len(), old.len());
        for d in &old {
            let path = snapshot.active.get(&d.id).expect("legacy id");
            assert_eq!(path.rect, d.rect);
            assert_eq!(path.primary(), d.rect.x == 0 && d.rect.y == 0);
            assert_eq!(path.rotation, d.rotation);
        }
    }
}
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
