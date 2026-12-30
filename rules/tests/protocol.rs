use switchly_rules::input::*;
use switchly_rules::wire::*;
#[test]
fn replay_late_moves_and_old_focus_ignored() {
    let mut order = Order::default();
    let mut f = Frame {
        epoch: 1,
        seq: 1,
        target: Some(("B".into(), (5, 6))),
        action: None,
    };
    assert!(order.take(&f));
    assert!(!order.take(&f));
    f.seq = 3;
    f.action = Some(Action::Press(Control::Button(0), true));
    assert!(order.take(&f));
    assert_eq!(order.position(), f.target.as_ref());
    f.seq = 2;
    f.action = None;
    assert!(!order.take(&f));
    f.epoch = 2;
    f.target = None;
    assert!(order.take(&f));
    assert_eq!(order.position(), None);
    f.epoch = 1;
    f.seq = 4;
    assert!(!order.take(&f));
}
#[test]
fn reject_bad_desktop() {
    use switchly_rules::display::*;
    let mut d = Display {
        id: "one".into(),
        number: 1,
        rect: Rect {
            x: -100,
            y: 0,
            w: 100,
            h: 100,
        },
        dpi: 96,
        rotation: 0,
    };
    assert!(valid_screens(&[d.clone()]));
    assert!(!valid_screens(&[d.clone(), d.clone()]));
    d.rect.x = i32::MAX;
    assert!(!valid_screens(&[d]));
}

#[test]
fn identify_codes_are_short() {
    assert!(label("A1"));
    assert!(label("C22"));
    assert!(!label("1A"));
    assert!(!label("a"));
    assert!(!label("A1\nB"));
}
