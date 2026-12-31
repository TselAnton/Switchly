use switchly_rules::{display::*, pointer::*};
fn setup() -> Pointer {
    let table = (0..3)
        .map(|i| Tile {
            peer: if i == 2 { "host" } else { "book" }.into(),
            id: i.to_string(),
            area: Rect {
                x: i * 100,
                y: 0,
                w: 100,
                h: 100,
            },
            native: Rect {
                x: if i == 2 { 0 } else { (i - 1) * 100 },
                y: 0,
                w: 100,
                h: 100,
            },
        })
        .collect();
    Pointer::new("host", table, (10, 10)).unwrap()
}
#[test]
fn captured_mouse_stays_local_until_release_even_at_the_same_pixel() {
    let mut p = setup();
    for _ in 0..3 {
        assert_eq!(p.motion_if_free((0, 10), false, || false), Effect::Local);
        assert_eq!(p.target(), ("host", "2", (0, 10)));
        assert_eq!(p.anchor(), (50, 50));
    }
    assert_eq!(p.motion_if_free((0, 10), false, || true), Effect::Enter);
    assert_eq!(p.target(), ("book", "1", (99, 10)));
    assert_eq!(p.home(), (0, 10));
}

#[test]
fn probe_capture_only_on_entry_not_while_parked() {
    let mut p = setup();
    let unexpected = || panic!("queried host capture without attempting entry");
    assert_eq!(p.motion_if_free((8, 8), false, unexpected), Effect::Local);
    assert_eq!(p.motion_if_free((0, 8), true, unexpected), Effect::Local);
    assert_eq!(p.motion((0, 8), false), Effect::Enter);
    assert_eq!(
        p.motion_if_free((-10, 0), false, unexpected),
        Effect::Remote
    );
    assert_eq!(
        p.motion_if_free((20, 0), false, unexpected),
        Effect::Return((0, 8))
    );
}

#[test]
fn click_after_crossing_and_return() {
    let mut p = setup();
    assert!(!p.remote());
    assert_eq!(p.motion((0, 10), false), Effect::Enter);
    assert_eq!(p.target(), ("book", "1", (99, 10)));
    assert_eq!(p.motion((-100, 0), false), Effect::Remote);
    assert_eq!(p.target(), ("book", "0", (-1, 10)));
    p.motion((1, 0), false);
    assert_eq!(p.motion((101, 0), false), Effect::Return((0, 10)));
    assert!(!p.remote());
}
#[test]
fn drag_and_emergency() {
    let mut p = setup();
    assert_ne!(p.motion((0, 10), true), Effect::Enter);
    assert_eq!(p.motion((0, 11), false), Effect::Local);
    p.motion((0, 11), false);
    assert!(p.remote());
    assert_eq!(p.home(), (0, 11));
    assert!(!p.remote());
}

#[test]
fn reconnection_keeps_target() {
    let mut p = setup();
    p.motion((0, 10), false);
    let mut changed = p.clone_tiles();
    changed[0].area.y += 20;
    assert!(p.reconfigure(changed));
    assert_eq!(p.target(), ("book", "1", (99, 10)));
    let mut gone = p.clone_tiles();
    gone.remove(1);
    assert!(!p.reconfigure(gone));
    assert!(!p.remote());
}

#[test]
fn shift_origin_while_remote() {
    let mut p = setup();
    p.motion((0, 10), false);
    let mut changed = p.clone_tiles();
    changed[1].native.x = -500;
    assert!(p.reconfigure(changed));
    assert_eq!(p.target(), ("book", "1", (-401, 10)));
}
