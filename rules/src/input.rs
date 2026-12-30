use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Control {
    Key(u16, bool),
    Button(u8),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Action {
    Press(Control, bool),
    Scroll(i16, bool),
}
#[derive(Default)]
pub struct Held(Vec<Control>);
impl Held {
    pub fn dragging(&self) -> bool {
        self.0.iter().any(|c| matches!(c, Control::Button(_)))
    }
    /// Only reconcile local buttons. Suppressed remote presses cannot be
    /// observed via the host's async button state.
    pub fn reconcile_buttons(&mut self, mut pressed: impl FnMut(u8) -> bool) {
        self.0.retain(|control| match control {
            Control::Button(i) => pressed(*i),
            Control::Key(..) => true,
        });
    }
    pub fn track(&mut self, event: Action) {
        if let Action::Press(c, down) = event {
            if down {
                if !self.0.contains(&c) {
                    self.0.push(c)
                }
            } else {
                self.0.retain(|v| *v != c)
            }
        }
    }
    pub fn modifiers(&self) -> Vec<Action> {
        self.0
            .iter()
            .filter(|c| matches!(c, Control::Key(29 | 42 | 54 | 56 | 91 | 92, _)))
            .map(|c| Action::Press(*c, true))
            .collect()
    }
    pub fn release(&mut self) -> Vec<Action> {
        self.0
            .drain(..)
            .rev()
            .map(|c| Action::Press(c, false))
            .collect()
    }
}

#[derive(Default)]
pub struct Gate {
    ready: bool,
    ignored: Vec<Control>,
}
impl Gate {
    pub fn ready(&mut self, pressed: bool) -> bool {
        self.ready |= !pressed;
        self.ready
    }
    pub fn transfer(&mut self, ups: &[Action]) {
        for a in ups {
            if let Action::Press(c @ Control::Key(scan, _), false) = *a
                && !matches!(scan, 29 | 42 | 54 | 56 | 91 | 92)
            {
                self.ignored.push(c)
            }
        }
    }
    pub fn ignore(&mut self, a: Action) -> bool {
        if let Action::Press(c, down) = a
            && self.ignored.contains(&c)
        {
            if !down {
                self.ignored.retain(|v| *v != c)
            }
            return true;
        }
        false
    }
}
