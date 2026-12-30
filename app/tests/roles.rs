use switchly::{service::*, store::*};
use switchly_rules::Role;
#[test]
fn setup_and_pin() {
    let mut s = Settings {
        client: true,
        ..Default::default()
    };
    assert!(s.role().is_err());
    s.target = "Работа".into();
    assert_eq!(s.role().unwrap(), Role::Client);
    s.client = false;
    assert_eq!(s.role().unwrap(), Role::Host);
}
#[test]
fn identity_and_revocation_survive_restart() {
    let dir = std::env::temp_dir().join(format!("sw-owner-{}", std::process::id()));
    let store = Store::open(dir.join("d"), dir.join("s")).unwrap();
    let (me, mut trust) = store.credentials().unwrap();
    let id = me.id();
    trust.peers.insert("Alice".into(), "Имя".into());
    store.save_trust(&trust).unwrap();
    let (again, mut trust) = store.credentials().unwrap();
    assert_eq!(again.id(), id);
    assert_eq!(trust.peers.len(), 1);
    trust.peers.clear();
    store.save_trust(&trust).unwrap();
    assert!(store.credentials().unwrap().1.peers.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn live_name_and_trust_consistency() {
    let mut s = Settings::default();
    let mut t = s.clone();
    t.name = "Other".into();
    assert!(!s.can_change(&t, true));
    assert!(s.can_change(&t, false));
    s.client = true;
    assert!(!s.can_change(&t, true));
    let trust = LiveTrust::default();
    let ctx = trust.clone();
    assert!(!ctx.known("id"));
    let mut data = Trust::default();
    data.peers.insert("id".into(), "name".into());
    trust.publish(&data);
    assert!(ctx.known("id"));
    trust.publish(&Trust::default());
    assert!(!ctx.known("id"));
}

#[test]
fn startup_flags_do_not_imply_each_other() {
    for startup in [false, true] {
        for auto in [false, true] {
            let s = Settings {
                startup,
                auto,
                ..Default::default()
            };
            assert_eq!(s.launch(true), startup.then_some(auto));
            assert_eq!(s.launch(false), Some(auto));
        }
    }
}

#[test]
fn failed_settings_cannot_start_old_role() {
    let root = std::env::temp_dir().join(format!("switchly-bad-{}", std::process::id()));
    let store = Store::open(root.join("d"), root.join("s")).unwrap();
    let mut service = Service::new(store.clone()).unwrap();
    std::fs::write(store.data.join("settings.tmp"), b"busy").unwrap();
    assert!(
        service
            .configure_start(Settings {
                client: true,
                target: "Host".into(),
                ..Default::default()
            })
            .is_err()
    );
    assert!(service.state.role.is_none());
    assert!(!service.settings.client);
    drop(service);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn revoke_keeps_host_and_unrelated_trust() {
    let root = std::env::temp_dir().join(format!("switchly-revoke-{}", std::process::id()));
    let store = Store::open(root.join("d"), root.join("s")).unwrap();
    let mut s = Service::new(store).unwrap();
    for id in ["a", "b"] {
        s.trust.peers.insert(id.into(), id.into());
    }
    s.state.start(Role::Host, "");
    s.revoke("b").unwrap();
    assert!(s.trust.peers.contains_key("a"));
    assert_eq!(s.state.role, Some(Role::Host));
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn revoke_unrelated_keeps_client_running() {
    let root = std::env::temp_dir().join(format!("sw-client-{}", std::process::id()));
    let store = Store::open(root.join("d"), root.join("s")).unwrap();
    let mut s = Service::new(store).unwrap();
    s.settings.client = true;
    s.settings.pin = Some("a".into());
    s.state.start(Role::Client, "Home");
    s.revoke("b").unwrap();
    assert_eq!(s.state.role, Some(Role::Client));
    s.revoke("a").unwrap();
    assert!(s.state.role.is_none());
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}
