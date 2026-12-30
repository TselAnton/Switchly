use std::fs;
use switchly::store::*;
#[test]
fn interrupt_each_write_and_recover() {
    let root = std::env::temp_dir().join(format!("switchly-test-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    for file in ["settings.json", "presets.json", "trust.dat"] {
        let path = root.join(file);
        replace(&path, b"old", || Ok(())).unwrap();
        assert!(replace(&path, b"bad", || Err(std::io::Error::other("test"))).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        replace(&path, b"new", || Ok(())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        fs::remove_file(path).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn restart_discards_torn_files() {
    let root = std::env::temp_dir().join(format!("sw-torn-{}", std::process::id()));
    let store = Store::open(root.join("d"), root.join("p")).unwrap();
    let (me, mut trust) = store.credentials().unwrap();
    trust.peers.insert("one".into(), "Home".into());
    store.save_trust(&trust).unwrap();
    for key in ["settings.json", "presets.json"] {
        store.save(key, &1).unwrap();
    }
    let paths = [
        store.data.join("settings.tmp"),
        store.data.join("presets.tmp"),
        store.private.join("identity.tmp"),
        store.private.join("trust.tmp"),
    ];
    for p in &paths {
        fs::write(p, b"{").unwrap()
    }
    let store = Store::open(store.data, store.private).unwrap();
    let (same, known) = store.credentials().unwrap();
    assert_eq!(me.id(), same.id());
    assert_eq!(trust.peers, known.peers);
    for key in ["settings.json", "presets.json"] {
        assert_eq!(store.load::<u8>(key).unwrap(), 1);
        store.save(key, &2).unwrap();
        assert_eq!(store.load::<u8>(key).unwrap(), 2)
    }
    store.save_trust(&known).unwrap();
    assert!(paths.iter().all(|p| !p.exists()));
    fs::remove_dir_all(root).unwrap();
}
