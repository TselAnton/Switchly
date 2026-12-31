use switchly::book::*;

#[test]
fn upgrade_discards_only_legacy_keep_and_preserves_selection_and_order() {
    use serde_json::json;
    let rect = json!({"x":-1080,"y":0,"w":1080,"h":1920});
    let old = |id: &str, key: &str, keep: bool| {
        json!({
            "id":id,"name":id, "keep":keep,"keys":["Ctrl",key],"numbers":[2],"order":["local"],
            "tiles":[{"id":"screen","peer":"local","native":rect,"area":rect}]
        })
    };
    let mut data =
        json!({"active":"Игры","presets":[old("Работа","1",true),old("Игры","2",false)]});
    let book: Book = serde_json::from_value(data.clone()).unwrap();
    book.validate().unwrap();
    for p in data["presets"].as_array_mut().unwrap() {
        p.as_object_mut().unwrap().remove("keep");
    }
    assert_eq!(serde_json::to_value(&book).unwrap(), data);
    let again: Book = serde_json::from_value(data).unwrap();
    assert_eq!(again.current().unwrap().name, "Игры");
}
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
