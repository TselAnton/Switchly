use switchly_rules::{
    Role,
    display::{Display, Rect},
    wire::*,
};

fn panel(id: &str) -> Display {
    Display {
        id: id.into(),
        number: 1,
        dpi: 96,
        rotation: 0,
        rect: Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        },
    }
}

fn request(revision: u64, ids: &[&str]) -> Selection {
    Selection {
        session: [1; 16],
        revision,
        ids: ids.iter().map(|s| s.to_string()).collect(),
    }
}

#[test]
fn only_host_can_select_unique_local_targets_or_release() {
    let mut client = DisplaySession::new(Role::Client, [1; 16]);
    let mut host = DisplaySession::new(Role::Host, [1; 16]);
    let available = [panel("b"), panel("c")];
    let valid = request(1, &["b"]);
    assert_eq!(host.receive(&valid, &available), RequestState::Invalid);
    for bad in [
        request(0, &["b"]),
        request(1, &["b", "b"]),
        request(1, &[""]),
        Selection {
            session: [2; 16],
            ..valid.clone()
        },
    ] {
        assert_eq!(client.receive(&bad, &available), RequestState::Invalid);
    }
    assert_eq!(client.receive(&valid, &available), RequestState::New);
    assert_eq!(client.receive(&valid, &available), RequestState::Repeat);
    assert_eq!(
        client.receive(&request(1, &["c"]), &available),
        RequestState::Invalid
    );
    assert_eq!(
        client.receive(&request(2, &[]), &available),
        RequestState::New
    );
    assert_eq!(client.receive(&valid, &available), RequestState::Stale);
}

#[test]
fn only_own_exclusions_are_selectable_and_refusal_consumes_revision() {
    let mut client = DisplaySession::new(Role::Client, [1; 16]);
    let mut catalog = Catalog {
        active: vec![panel("a")],
        excluded: vec![panel("b")],
    };
    assert_eq!(catalog.active.len(), 1);
    let available = catalog.available().unwrap();
    assert_eq!(
        client.receive(&request(1, &["b"]), &available),
        RequestState::New
    );
    // C is physically present but disabled before the session.
    assert_eq!(
        client.receive(&request(3, &["c"]), &available),
        RequestState::Unavailable
    );
    assert_eq!(
        client.receive(&request(2, &["a"]), &available),
        RequestState::Stale
    );
    catalog.active.push(panel("c"));
    let updated = catalog.available().unwrap();
    assert_eq!(
        client.receive(&request(3, &["c"]), &updated),
        RequestState::Unavailable
    );
    assert_eq!(
        client.receive(&request(4, &["c"]), &updated),
        RequestState::New
    );
    catalog.excluded.push(panel("a"));
    assert!(catalog.available().is_none());
}

#[test]
fn only_once_and_only_for_the_latest_selection_in_this_session() {
    let mut host = DisplaySession::new(Role::Host, [1; 16]);
    let mut client = DisplaySession::new(Role::Client, [1; 16]);
    let available = [panel("b"), panel("c")];
    assert!(client.issue(1, vec![], &available).is_none());
    assert!(host.issue(1, vec!["foreign".into()], &available).is_none());
    let old = host.issue(1, vec!["b".into()], &available).unwrap();
    let current = host.issue(2, vec!["c".into()], &available).unwrap();
    assert!(host.issue(2, vec![], &available).is_none());
    let mut result = DisplayResult {
        session: old.session,
        revision: old.revision,
        actual: vec![panel("b")],
        failure: None,
    };
    assert!(!host.accept(&result));
    result.revision = current.revision;
    assert!(!host.accept(&result)); // wrong successful set
    result.actual = vec![panel("c"), panel("c")];
    assert!(!host.accept(&result));
    result.actual = vec![panel("c")];
    result.session = [9; 16];
    assert!(!host.accept(&result));
    result.session = current.session;
    assert!(!client.accept(&result));
    assert!(host.accept(&result));
    assert!(!host.accept(&result));
    host.issue(3, vec!["b".into()], &available).unwrap();
    result.revision = 3;
    result.failure = Some(DisplayFailure::Rejected);
    assert!(host.accept(&result));
}
