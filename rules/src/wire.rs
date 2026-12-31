use crate::{
    display::{Display, Point},
    input::Action,
};
use serde::{Deserialize, Serialize};
mod displays;
pub use displays::*;
#[derive(Clone, Serialize, Deserialize)]
pub struct Frame {
    pub epoch: u64,
    pub seq: u64,
    pub target: Option<(String, Point)>,
    pub action: Option<Action>,
}

#[derive(Default)]
pub struct Order {
    last: (u64, u64),
    position: Option<(String, Point)>,
}
impl Order {
    pub fn take(&mut self, frame: &Frame) -> bool {
        let next = (frame.epoch, frame.seq);
        if next <= self.last {
            return false;
        }
        self.last = next;
        self.position = frame.target.clone();
        true
    }
    pub fn clear_position(&mut self) {
        self.position = None;
    }
    pub fn position(&self) -> Option<&(String, Point)> {
        self.position.as_ref()
    }
}
pub fn valid_screens(list: &[Display]) -> bool {
    list.len() <= 64
        && list.iter().enumerate().all(|(i, d)| {
            d.rect.valid()
                && d.rotation < 4
                && d.dpi > 0
                && d.id.len() <= 128
                && !d.id.is_empty()
                && list[..i].iter().all(|p| p.id != d.id)
        })
}
#[derive(Clone, Serialize, Deserialize)]
pub enum Packet {
    Select(Selection),
    DisplayResult(DisplayResult),
    Screens(Catalog),
    // Client activation revision captured when this route was created.
    Input(u32, Frame),
    Ping,
    Policy {
        mode: u8,
        active: bool,
        revision: u32,
    },
    Identify(Vec<(String, String)>),
}
pub fn label(value: &str) -> bool {
    (2..=5).contains(&value.len())
        && value.as_bytes()[0].is_ascii_uppercase()
        && value.as_bytes()[1..].iter().all(u8::is_ascii_digit)
}
