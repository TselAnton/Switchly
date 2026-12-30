use switchly::book::*;
#[test]
fn builtin_not_persisted_as_selection() {
    let mut b = Book::default();
    assert!(b.current().is_none());
    assert!(b.select("unknown").is_err());
    assert!(b.active.is_none());
}
#[test]
fn failed_write_does_not_publish_selection() {
    let mut b = Book::default();
    let mut next = b.clone();
    next.active = Some("id".into());
    use switchly_rules::display::*;
    let r = Rect {
        x: 0,
        y: 0,
        w: 100,
        h: 100,
    };
    next.presets.push(Preset {
        id: "id".into(),
        name: "name".into(),
        tiles: vec![Tile {
            peer: "local".into(),
            id: "screen".into(),
            area: r,
            native: r,
        }],
        ..Default::default()
    });
    let mut called = false;
    assert!(
        b.commit(next, |_| {
            called = true;
            anyhow::bail!("fail")
        })
        .is_err()
    );
    assert!(called);
    assert!(b.active.is_none());
}

#[test]
fn shortcut_and_unicode_conflicts() {
    assert_eq!(
        hotkey(&["Ctrl".into(), "Alt".into(), "1".into()]).unwrap(),
        Some((3, 49))
    );
    assert!(hotkey(&["Ctrl".into(), "Alt".into()]).is_err());
    assert_eq!(hotkey(&[]).unwrap(), None);
    assert_eq!(normalized("  И\u{306}  "), normalized("й"));
}
