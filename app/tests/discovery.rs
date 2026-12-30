use switchly::discovery::*;
#[test]
fn duplicates_need_specific_selection_and_renames_follow_trust() {
    let fake = |id: &str| Host {
        name: "Дом".into(),
        id: id.into(),
        cert: vec![],
        addresses: vec![],
    };
    let mut list = vec![fake("a"), fake("b")];
    assert!(choose(&list, "Дом", None).is_none());
    assert_eq!(choose(&list, "Дом", Some("b")).unwrap().id, "b");
    list[1].name = "Игры".into();
    assert!(choose(&list, "Дом", Some("c")).is_none());
    assert_eq!(choose(&list, "Дом", Some("b")).unwrap().name, "Игры");
    assert!(choose(&list, "", None).is_none());
}
#[test]
fn advertisement_fits_txt_records() {
    let cert = vec![254; 384];
    let props = properties("Дом", &cert);
    assert!(props.iter().all(|(k, v)| k.len() + v.len() < 255));
    assert_eq!(certificate(|k| props.get(k).cloned()).unwrap(), cert);
}
#[test]
fn trimmed_host() {
    let list = [Host {
        name: " Дом ".into(),
        id: "a".into(),
        cert: vec![],
        addresses: vec![],
    }];
    assert!(choose(&list, " дом ", None).is_some());
    assert!(!valid_name("   "));
    assert!(!valid_name(&"a".repeat(161)));
}
