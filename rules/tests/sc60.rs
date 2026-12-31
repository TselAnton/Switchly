mod screens;
use screens::*;
use switchly_rules::layout::effective;
use switchly_rules::pointer::{Effect, Pointer};

#[test]
fn hidden_game_pointer_cannot_escape_c_onto_the_excluded_windows_copy_of_b() {
    let mut pair = work();
    pair.pc[1].display.rect.x = 2560;
    let route = effective(&pair.saved, |t| pair.resolve(t));
    let mut p = Pointer::new("local", route, (2570, 500)).unwrap();
    let overshoot = (2510, 500);
    assert!(pair.pc[0].display.rect.contains(overshoot));
    assert_eq!(
        p.motion_if_free(overshoot, false, || false),
        Effect::Warp((2560, 500))
    );
    assert_eq!(p.target(), ("local", "pc-C", (2560, 500)));
    assert_eq!(p.motion_if_free((2560, 500), false, || true), Effect::Enter);
    assert_eq!(p.target(), ("laptop", "laptop-B", (4479, 500)));
}

#[test]
fn switching_b_to_pc_keeps_a_and_tracks_the_moved_host_display() {
    for preset_first in [false, true] {
        let mut pair = work();
        // C starts to the right of B in Windows. B changes input and C moves to x=0.
        pair.pc[1].display.rect.x = 2560;
        let route = |pair: &Pair| effective(&pair.saved, |t| pair.resolve(t));
        let mut p = Pointer::new("local", route(&pair), (2700, 500)).unwrap();
        assert_eq!(p.motion((2560, 500), false), Effect::Enter);
        assert_eq!(p.motion((-2560, 0), false), Effect::Remote);
        assert_eq!(p.motion((-1919, 0), false), Effect::Remote);
        assert_eq!(p.target(), ("laptop", "laptop-A", (0, 500)));
        for preset in [preset_first, !preset_first] {
            if preset {
                pair.saved[1].peer = "local".into();
                pair.saved[1].id = pair.pc[0].display.id.clone();
            } else {
                pair.laptop[1].active = false;
                pair.pc[0].display.rect.x = -2560;
                pair.pc[1].display.rect.x = 0;
            }
            assert!(p.reconfigure(route(&pair)));
            assert_eq!(p.target(), ("laptop", "laptop-A", (0, 500)));
        }
        assert_eq!(p.anchor(), (540, 960));
        assert_eq!(p.motion((12, 4), false), Effect::Remote);
        assert_eq!(p.target(), ("laptop", "laptop-A", (12, 504)));
        assert_eq!(p.home(), (0, 500));
    }
}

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
