use switchly_rules::recovery::*;

// The checkpoint outlives both endpoints. Its owner serializes access, as the
// proposed local helper would while holding the per-session Windows mutex.
#[derive(Default)]
struct Lab {
    live: Vec<u8>,
    saved: Option<Checkpoint<Vec<u8>>>,
    writes: usize,
    fail_save: bool,
    fail_clear: bool,
    missing: bool,
    mismatch: bool,
}

impl System for Lab {
    type Snapshot = Vec<u8>;
    fn read(&self) -> Self::Snapshot {
        self.live.clone()
    }
    fn checkpoint(&self) -> Option<Checkpoint<Self::Snapshot>> {
        self.saved.clone()
    }
    fn save(&mut self, value: Option<Checkpoint<Self::Snapshot>>) -> bool {
        if (value.is_some() && self.fail_save) || (value.is_none() && self.fail_clear) {
            return false;
        }
        self.saved = value;
        true
    }
    fn apply(&mut self, target: &Self::Snapshot) -> bool {
        assert!(self.saved.is_some(), "changed Windows before saving");
        // Third attached output was disabled in Windows before the session.
        assert!(!target.contains(&3), "revived an initially disabled output");
        if self.missing && target.contains(&2) {
            return false;
        }
        self.writes += 1;
        if !self.mismatch {
            self.live.clone_from(target);
        }
        true
    }
}

fn lab() -> Lab {
    Lab {
        live: vec![1, 2],
        ..Default::default()
    }
}

#[test]
fn failed_save_or_missing_helper_cannot_change_windows() {
    let mut os = lab();
    os.fail_save = true;
    assert_eq!(change(&mut os, 1, &vec![2], || true), Outcome::Blocked);
    os.fail_save = false;
    assert_eq!(change(&mut os, 1, &vec![2], || false), Outcome::Blocked);
    assert_eq!(os.writes, 0);
    assert!(os.saved.is_none());
}

#[test]
fn keep_first_snapshot_through_presets_and_ignore_old_disconnect() {
    let mut os = lab();
    assert_eq!(change(&mut os, 1, &vec![1, 2], || true), Outcome::Unchanged);
    assert!(os.saved.is_none());
    assert_eq!(change(&mut os, 1, &vec![2], || true), Outcome::Applied);
    assert_eq!(change(&mut os, 1, &vec![1], || true), Outcome::Applied);
    assert_eq!(change(&mut os, 2, &vec![2], || true), Outcome::Blocked);
    assert_eq!(recover(&mut os, 1), Outcome::Restored);
    assert_eq!(os.live, [1, 2]);
    assert_eq!(change(&mut os, 2, &vec![2], || true), Outcome::Applied);
    assert_eq!(recover(&mut os, 1), Outcome::Unchanged);
    assert_eq!(os.live, [2]);
    assert_eq!(recover(&mut os, 2), Outcome::Restored);
    assert_eq!(recover(&mut os, 2), Outcome::Unchanged);
    assert_eq!(os.writes, 5);
}

#[test]
fn disconnect_during_apply_is_recovered_without_network() {
    let mut os = lab();
    let mut checks = 0;
    let result = change(&mut os, 1, &vec![2], || {
        checks += 1;
        checks == 1
    });
    assert_eq!(result, Outcome::Restored);
    assert_eq!(os.live, [1, 2]);
    assert!(os.saved.is_none());
    assert_eq!(os.writes, 2);
    assert_eq!(change(&mut os, 2, &vec![2], || true), Outcome::Applied);
    assert_eq!(change(&mut os, 2, &vec![1], || false), Outcome::Restored);
    assert_eq!(os.live, [1, 2]);
}

#[test]
fn missing_monitor_or_mismatch_retains_recovery_across_restart_and_failed_cleanup() {
    let mut os = lab();
    assert_eq!(change(&mut os, 7, &vec![1], || true), Outcome::Applied);
    os.missing = true;
    assert_eq!(recover(&mut os, 7), Outcome::Pending);
    let mut os = Lab {
        live: os.live,
        saved: os.saved,
        ..Default::default()
    };
    let session = os.checkpoint().unwrap().session;
    os.mismatch = true;
    assert_eq!(recover(&mut os, session), Outcome::Pending);
    os.mismatch = false;
    os.fail_clear = true;
    assert_eq!(recover(&mut os, session), Outcome::Pending);
    assert!(os.saved.is_some());
    let writes = os.writes;
    os.fail_clear = false;
    assert_eq!(recover(&mut os, session), Outcome::Restored);
    assert!(os.saved.is_none());
    assert_eq!(os.live, [1, 2]);
    assert_eq!(recover(&mut os, session), Outcome::Unchanged);
    assert_eq!(os.writes, writes);
}

#[test]
fn disabled_screen_in_saved_selection_stays_off_through_apply_and_recovery() {
    use switchly_rules::layout::{Local, Plan, plan};
    let mut os = lab();
    let attached = ["1", "2", "3"].map(|id| Local {
        id,
        active: id != "3",
        primary: id == "1",
        excluded: false,
    });
    let Plan::Apply { ids, .. } = plan(&attached, &["2", "3"]) else {
        panic!("missing plan")
    };
    let target = ids.iter().map(|s| s.parse().unwrap()).collect();
    assert_eq!(change(&mut os, 1, &target, || true), Outcome::Applied);
    assert_eq!(os.live, [2]);
    assert_eq!(recover(&mut os, 1), Outcome::Restored);
    assert_eq!(os.live, [1, 2]);
}
