/// Bounded interval sample in microseconds. No event payloads.
#[derive(Default)]
pub struct Series(Vec<u64>);
impl Series {
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn record(&mut self, micros: u64) {
        if self.len() < 65536 {
            self.0.push(micros)
        }
    }
    pub fn summary(&self) -> Option<[u64; 4]> {
        if self.is_empty() {
            return None;
        }
        let mut values = self.0.clone();
        values.sort_unstable();
        Some([50, 95, 99, 100].map(|q| values[(q * values.len()).div_ceil(100) - 1]))
    }
}
pub fn difference(reference: [u64; 4], candidate: [u64; 4]) -> [i128; 4] {
    std::array::from_fn(|i| candidate[i] as i128 - reference[i] as i128)
}
