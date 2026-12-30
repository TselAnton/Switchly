use switchly_rules::input::*;
#[test]
fn transfer_releases_everything_but_only_replays_modifiers() {
    let mut held = Held::default();
    let shift = Control::Key(42, false);
    let letter = Control::Key(30, false);
    held.track(Action::Press(shift, true));
    held.track(Action::Press(letter, true));
    held.track(Action::Press(letter, true));
    assert_eq!(held.modifiers(), vec![Action::Press(shift, true)]);
    assert_eq!(
        held.release(),
        vec![Action::Press(letter, false), Action::Press(shift, false)]
    );
    assert!(held.release().is_empty());
}
#[test]
fn dropped_mouse_up_recovered_locally() {
    let mut held = Held::default();
    held.track(Action::Scroll(120, false));
    held.track(Action::Press(Control::Button(0), true));
    assert!(held.dragging());
    assert_eq!(
        held.release(),
        vec![Action::Press(Control::Button(0), false)]
    );
    assert!(!held.dragging());
}

#[test]
fn lost_release_does_not_block_edges_or_cancel_real_drags() {
    let mut held = Held::default();
    let shift = Action::Press(Control::Key(54, false), true);
    held.track(shift);
    held.track(Action::Press(Control::Button(0), true));
    held.track(Action::Press(Control::Button(4), true));
    held.reconcile_buttons(|i| i == 4);
    assert!(held.dragging());
    held.reconcile_buttons(|_| false);
    assert!(!held.dragging());
    assert_eq!(held.modifiers(), vec![shift]);
}

#[test]
fn wait_for_preexisting_press_and_suppress_repeat() {
    let mut gate = Gate::default();
    assert!(!gate.ready(true));
    assert!(gate.ready(false));
    let letter = Action::Press(Control::Key(30, false), true);
    let up = Action::Press(Control::Key(30, false), false);
    gate.transfer(&[up]);
    assert!(gate.ignore(letter));
    assert!(gate.ignore(up));
    assert!(!gate.ignore(letter));
}
