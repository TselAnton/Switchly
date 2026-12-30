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
