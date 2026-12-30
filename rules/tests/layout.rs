use switchly_rules::{display::*, layout::*};
fn tile(peer: &str, x: i32) -> Tile {
    let r = Rect {
        x,
        y: 0,
        w: 100,
        h: 100,
    };
    Tile {
        peer: peer.into(),
        id: x.to_string(),
        area: r,
        native: r,
    }
}
#[test]
fn active_and_fallback() {
    let t = vec![tile("local", 0), tile("book", 100), tile("local", 200)];
    let available = |s: &Tile| Some(s.native);
    assert_eq!(effective(&t, false, available), t);
    assert!(effective(&t, false, |s| (s.peer == "local").then_some(s.native)).is_empty());
    let offline = effective(&t, true, |s| (s.peer == "local").then_some(s.native));
    assert_eq!(offline.len(), 2);
    assert!(offline[0].area.touches(offline[1].area));
    assert_eq!(t[2].area.x, 200);
    assert!(effective(&t, true, |s| (s.peer == "book").then_some(s.native)).is_empty());
    assert!(effective(&[], true, available).is_empty());
}
#[test]
fn unknown_never_join_and_missing_middle_reconnects() {
    let t = vec![tile("book", 0), tile("book", 100), tile("local", 200)];
    let v = effective(&t, false, |s| (s.id != "100").then_some(s.native));
    assert_eq!(v.len(), 2);
    assert!(v[0].area.touches(v[1].area));
    assert_eq!(t[1].area.x, 100);
}

#[test]
fn preserve_connected_component_after_missing_screen() {
    let t = vec![
        tile("local", 0),
        tile("book", 100),
        tile("book", 300),
        tile("book", 200),
    ];
    let v = effective(&t, false, |s| (s.id != "100").then_some(s.native));
    assert_eq!(v[1].area.x, 200);
    assert_eq!(v[2].area.x, 100);
}
