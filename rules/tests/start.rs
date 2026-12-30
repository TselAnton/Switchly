use switchly_rules::{Route, Startup};

#[test]
fn clean_start_keeps_all_host_displays_local() {
    let state = Startup::default();
    assert_eq!(state.route, Route::Windows);
    assert!(state.role.is_none());
    assert_eq!(state.selected, None);
}
#[test]
fn roles_are_exclusive_and_empty_target_is_invalid() {
    use switchly_rules::Role::*;
    let mut s = Startup::default();
    assert!(!s.start(Client, "  "));
    assert!(s.start(Host, ""));
    assert!(!s.start(Client, "Дом"));
    assert_eq!(s.role, Some(Host));
    s.stop();
    assert!(s.start(Client, "Дом"));
}

#[test]
fn recover_only_running_role() {
    use switchly_rules::Role::*;
    let mut s = Startup::default();
    assert!(!s.retry(false, false));
    s.start(Client, "Дом");
    assert!(s.retry(false, false));
    assert!(!s.retry(true, false));
    assert!(!s.retry(false, true));
    s.stop();
    assert!(!s.retry(false, false));
}

#[test]
fn disconnect_keeps_role_but_emergency_stops() {
    use switchly_rules::Role::*;
    let mut s = Startup::default();
    s.start(Host, "");
    s.capture_ended(false);
    assert_eq!(s.role, Some(Host));
    s.capture_ended(true);
    assert_eq!(s.role, None);
}
