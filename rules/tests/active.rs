use switchly_rules::layout::{Local, Plan, plan};

fn display(id: &str, active: bool, primary: bool, excluded: bool) -> Local<'_> {
    Local {
        id,
        active,
        primary,
        excluded,
    }
}

#[test]
fn work_rest_work_preserves_the_current_primary_and_ignores_unowned_disables() {
    let a = display("a", true, true, false);
    let b = display("b", true, false, false);
    let disabled = display("b", false, false, false);
    let excluded = display("b", false, false, true);
    assert_eq!(plan(&[a, b], &["b", "a"]), Plan::Unchanged);
    assert_eq!(
        plan(&[a, b], &["a"]),
        Plan::Apply {
            primary: "a",
            ids: vec!["a"]
        }
    );
    assert_eq!(
        plan(&[excluded, a], &["b", "a"]),
        Plan::Apply {
            primary: "a",
            ids: vec!["a", "b"]
        }
    );
    assert_eq!(plan(&[disabled, a], &["b", "a"]), Plan::Unchanged);
    assert_eq!(plan(&[a], &["b", "a"]), Plan::Unchanged);
}

#[test]
fn reactivating_an_earlier_id_does_not_steal_primary() {
    let a = display("a", false, false, true);
    let b = display("b", true, true, false);
    assert_eq!(
        plan(&[a, b], &["a", "b"]),
        Plan::Apply {
            primary: "b",
            ids: vec!["a", "b"]
        }
    );
}

#[test]
fn never_drop_last_screen_or_choose_an_ambiguous_target() {
    let b = display("b", true, true, false);
    let c = display("c", true, false, false);
    let d = display("d", true, false, false);
    for screens in [[b, c, d], [d, b, c]] {
        assert_eq!(
            plan(&screens, &["c"]),
            Plan::Apply {
                primary: "c",
                ids: vec!["c"]
            }
        );
        assert_eq!(
            plan(&screens, &["d", "c"]),
            Plan::Apply {
                primary: "c",
                ids: vec!["c", "d"]
            }
        );
    }
    for invalid in [&[][..], &["c"], &["b", "b"]] {
        assert_eq!(plan(&[b], invalid), Plan::Refuse);
    }
    assert_eq!(plan(&[b, b], &["b"]), Plan::Refuse);
    assert_eq!(plan(&[c], &["c"]), Plan::Refuse);
    assert_eq!(
        plan(&[b, display("c", false, false, false)], &["c"]),
        Plan::Refuse
    );
}
