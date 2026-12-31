#[derive(Default, Copy, Clone, PartialEq, Eq, Debug)]
pub struct Direction {
    pub send: bool,
    pub receive: bool,
}
pub fn effective(local: u8, other: u8, active: bool) -> Direction {
    Direction {
        send: active && matches!(local, 0 | 1) && matches!(other, 0 | 2),
        receive: active && matches!(local, 0 | 2) && matches!(other, 0 | 1),
    }
}
#[derive(Default)]
pub struct Watch {
    last: Option<(u64, u32)>,
}
impl Watch {
    pub fn changed(&mut self, generation: u64, seq: u32) -> bool {
        // Zero means Windows cannot report a sequence. Keep the last known
        // number and never send the first readable snapshot of a new grant.
        if seq == 0 {
            return false;
        }
        let last = self.last.replace((generation, seq));
        last.is_some_and(|(g, n)| n != 0 && n != seq && g == generation)
    }
    pub fn applied(&mut self, seq: u32) {
        if let Some(last) = &mut self.last {
            last.1 = seq
        }
    }
}
pub const LIMIT: usize = 40 * 1024 * 1024;
pub fn valid(w: u32, h: u32, bytes: &[u8]) -> bool {
    if bytes.len() > LIMIT || bytes.is_empty() {
        return false;
    }
    if (w, h) == (0, 0) {
        !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok()
    } else {
        w <= 16384 && h <= 16384 && w as usize * h as usize * 4 == bytes.len()
    }
}
impl Watch {
    pub fn begin(&mut self, generation: u64, baseline: u32) {
        if self.last.is_none_or(|(g, _)| g != generation) {
            self.last = Some((generation, baseline))
        }
    }
}
