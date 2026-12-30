mod screens;
use screens::*;
use switchly_rules::layout::effective;

#[test]
fn work_excludes_the_pc_copy_of_b_but_does_not_move_a_dialog_on_it_in_013() {
    let pair = work();
    let b = &pair.pc[0];
    let c = &pair.pc[1];
    assert!(b.primary && pair.laptop[0].primary);
    assert_ne!(b.display.id, pair.laptop[1].display.id);
    let route = effective(&pair.saved, |t| pair.resolve(t));
    assert_eq!(route.len(), 3);
    assert_eq!(route[1].id, pair.laptop[1].display.id);
    assert_eq!(route[2].native, c.display.rect);
    assert!(route[2].native.x < 0);
    // Model the two placements on the original Windows primary, never a folder path.
    for button in [(600, 500), (720, 540)] {
        assert!(b.display.rect.contains(button));
        assert!(
            !route
                .iter()
                .any(|t| t.peer == "local" && t.native.contains(button))
        );
    }
    assert_ne!(b.display.dpi, c.display.dpi);
    assert_eq!((b.hz, c.hz), (144, 60));
    assert_eq!(c.display.rotation, 1);
    assert!(c.display.rect.h > c.display.rect.w);
}

#[test]
fn disabled_and_missing_are_distinct_and_do_not_erase_saved_screens() {
    let mut pair = work();
    pair.laptop[1].active = false;
    assert!(pair.laptop[1].present);
    assert!(pair.resolve(&pair.saved[1]).is_none());
    pair.pc[1].present = false;
    pair.pc[1].active = false;
    assert!(effective(&pair.saved, |t| pair.resolve(t)).is_empty());
    assert_eq!(pair.saved.len(), 3);
}
