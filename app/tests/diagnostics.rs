use std::{fs, path::PathBuf};
use switchly::diagnostics::*;
fn scratch(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("sw-events-{}-{tag}", std::process::id()));
    fs::create_dir(&p).unwrap();
    p
}
fn files(p: &std::path::Path) -> String {
    fs::read_dir(p)
        .unwrap()
        .map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
        .collect()
}
#[test]
fn both_sides_observe_only_local_changes() {
    let p = scratch("cursor");
    let d = Diagnostics::new(p.clone());
    let mut host = Cursor::default();
    let mut client = Cursor::default();
    let log = d.recorder();
    host.host(Some(("id1", "Работа")), &log);
    host.host(Some(("id1", "Работа")), &log);
    host.host(Some(("id2", "Работа")), &log);
    // The remote side has not accepted a frame yet.
    assert_eq!(d.drain().len(), 2);
    client.client(true, "Дом", &log);
    client.client(true, "Дом", &log);
    host.host(None, &log);
    client.client(false, "Дом", &log);
    client.client(false, "Дом", &log);
    let rows = d.drain();
    assert_eq!(rows.len(), 3);
    assert!(rows[0].message.contains("вошёл"));
    assert!(rows[1].message.contains("вернулся"));
    assert!(rows[2].message.contains("вышел"));
    drop(d);
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn attempts_recovery_stop_privacy_and_restart() {
    let p = scratch("history");
    let mut d = Diagnostics::new(p.clone());
    d.connected("private-id", "Ноутбук");
    d.ended("private-id", "Ноутбук", End::Timeout);
    for _ in 0..2 {
        d.attempt("Ноутбук", true);
    }
    d.connected("private-id", "Ноутбук");
    d.ended("private-id", "Ноутбук", End::Manual);
    d.connected("private-id", "Ноутбук");
    d.save_failed(
        Area::Settings,
        &std::io::Error::new(std::io::ErrorKind::PermissionDenied, "sensitive-secret").into(),
    );
    let rows = d.drain();
    assert_eq!(rows.len(), 7);
    assert_eq!(rows.iter().filter(|r| r.issue).count(), 1);
    assert!(rows[1].message.contains("время"));
    assert!(rows[4].message.contains("восстановлена"));
    assert!(rows[5].message.contains("закрыто"));
    assert!(rows[6].message.contains("Установлено"));
    assert!(rows.iter().all(|r| r.time.len() == 8));
    drop(d);
    let d = Diagnostics::new(p.clone());
    assert!(d.drain().is_empty());
    drop(d);
    let s = files(&p);
    assert_eq!(s.matches("Повторная").count(), 2);
    assert!(s.contains("Ошибка сохранения"));
    assert!(s.contains("настроек") && s.contains("доступ"));
    assert!(!s.contains("private-id") && !s.contains("sensitive-secret"));
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn opens_only_local_directory_and_reports_failures() {
    let root = scratch("folder");
    let folder = root.join("logs");
    let d = Diagnostics::new(folder.clone());
    drop(d);
    fs::remove_dir_all(&folder).unwrap();
    reveal_with(&folder, |p| {
        assert_eq!(p, folder);
        assert_eq!(fs::read_dir(p)?.count(), 0);
        Ok(())
    })
    .unwrap();
    assert!(reveal_with(&folder, |_| Err(std::io::Error::other("blocked"))).is_err());
    fs::remove_dir(&folder).unwrap();
    fs::write(&folder, "not a folder").unwrap();
    assert!(reveal_with(&folder, |_| panic!("invalid folder")).is_err());
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn retention_boundaries_and_unrelated_files() {
    let p = scratch("retention");
    let f = |s: u64| p.join(format!("switchly-{s}.log"));
    let now = 900000;
    for n in [now - AGE - 1, now - AGE, now - 2, now - 1] {
        fs::write(f(n), "1234").unwrap()
    }
    fs::write(p.join("other.log"), "keep").unwrap();
    prune(&p, now, LIMIT).unwrap();
    assert!(!f(now - AGE - 1).exists());
    assert!(f(now - AGE).exists());
    prune(&p, now, 8).unwrap();
    assert!(!f(now - AGE).exists());
    assert!(f(now - 2).exists());
    assert!(f(now - 1).exists());
    assert!(p.join("other.log").exists());
    assert_eq!((AGE, LIMIT), (432000, 20_000_000));
    // Repeat at the exact production limit before overflowing by one byte.
    fs::File::create(f(now))
        .unwrap()
        .set_len(LIMIT - 8)
        .unwrap();
    prune(&p, now, LIMIT).unwrap();
    assert!(f(now - 2).exists());
    fs::write(f(now + 1), "x").unwrap();
    prune(&p, now + 1, LIMIT).unwrap();
    assert!(!f(now - 2).exists());
    assert!(f(now - 1).exists() && f(now).exists() && f(now + 1).exists());
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn interrupted_transition_cannot_report_an_entry_or_record_private_data() {
    use switchly_rules::{
        input::{Action, Control},
        wire::Frame,
    };
    let p = scratch("rejected");
    let d = Diagnostics::new(p.clone());
    let mut playback = switchly::hooks::Playback::new("Дом".into(), d.recorder());
    let frame = Frame {
        epoch: 1,
        seq: 1,
        target: Some(("private-screen".into(), (94821, 77541))),
        action: Some(Action::Press(Control::Key(73, false), true)),
    };
    assert!(playback.accept(frame, &[]).is_err());
    drop(playback);
    assert!(d.drain().is_empty());
    drop(d);
    let log = files(&p);
    for value in [
        "private-screen",
        "94821",
        "77541",
        "Key(",
        "Press(",
        "Курсор",
    ] {
        assert!(!log.contains(value));
    }
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn disk_failure_does_not_disable_journal() {
    let p = scratch("unavailable");
    let bad = p.join("file");
    fs::write(&bad, "busy").unwrap();
    let d = Diagnostics::new(bad);
    for _ in 0..10000 {
        d.attempt("Test", true);
    }
    assert_eq!(d.drain().len(), 10000);
    drop(d);
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn journal_retries_delivery_and_replays_on_ready() {
    let p = scratch("delivery");
    let d = Diagnostics::new(p.clone());
    d.attempt("Host", false);
    let mut feed = Feed::default();
    feed.sync(&d, |_, _| false);
    feed.sync(&d, |offset, rows| {
        assert_eq!((offset, rows.len()), (0, 1));
        true
    });
    feed.sync(&d, |_, _| panic!("duplicate"));
    feed.ready();
    feed.sync(&d, |offset, rows| {
        assert_eq!((offset, rows.len()), (0, 1));
        true
    });
    drop(d);
    fs::remove_dir_all(p).unwrap();
}
