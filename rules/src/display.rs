use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Display {
    pub id: String,
    pub number: u32,
    pub rect: Rect,
    pub dpi: u32,
    pub rotation: u32,
}

pub type Point = (i32, i32);
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    pub peer: String,
    pub id: String,
    pub area: Rect,
    pub native: Rect,
}
impl Rect {
    pub fn valid(self) -> bool {
        (1..=65536).contains(&self.w)
            && (1..=65536).contains(&self.h)
            && self.x.unsigned_abs() < 10_000_000
            && self.y.unsigned_abs() < 10_000_000
    }
    pub fn right(self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(self) -> i32 {
        self.y + self.h
    }
    pub fn clamp(self, p: Point) -> Point {
        (
            p.0.clamp(self.x, self.right() - 1),
            p.1.clamp(self.y, self.bottom() - 1),
        )
    }
    pub fn contains(self, p: Point) -> bool {
        self.clamp(p) == p
    }
    pub fn overlaps(self, b: Self) -> bool {
        self.x < b.right() && b.x < self.right() && self.y < b.bottom() && b.y < self.bottom()
    }
    pub fn touches(self, b: Self) -> bool {
        self.side(b).is_some()
    }
    fn side(self, b: Self) -> Option<Point> {
        if self.y < b.bottom() && b.y < self.bottom() {
            if self.right() == b.x {
                return Some((1, 0));
            }
            if b.right() == self.x {
                return Some((-1, 0));
            }
        }
        if self.x < b.right() && b.x < self.right() {
            if self.bottom() == b.y {
                return Some((0, 1));
            }
            if b.bottom() == self.y {
                return Some((0, -1));
            }
        }
        None
    }
}
pub fn distance(a: Point, b: Point) -> i64 {
    (i64::from(a.0) - i64::from(b.0)).pow(2) + (i64::from(a.1) - i64::from(b.1)).pow(2)
}
impl Tile {
    pub fn native_point(&self, p: Point) -> Point {
        self.native.clamp((
            self.native.x + (p.0 - self.area.x),
            self.native.y + (p.1 - self.area.y),
        ))
    }
}
/// Traverse at most one shared edge per event. Close ties in preset order.
pub fn step(tiles: &[Tile], from: usize, p: Point, dragging: bool) -> (usize, Point) {
    let t = &tiles[from];
    let here = t.area.clamp(p);
    if p == here {
        return (from, p);
    }
    let direction = ((p.0 - here.0).signum(), (p.1 - here.1).signum());
    tiles
        .iter()
        .enumerate()
        .filter_map(|(i, to)| {
            let (x, y) = t.area.side(to.area)?;
            if x * direction.0 + y * direction.1 != 1 || (dragging && to.peer != t.peer) {
                return None;
            }
            let edge = to.area.clamp(here);
            Some((i, edge))
        })
        .min_by_key(|(_, edge)| distance(p, *edge))
        .unwrap_or((from, here))
}
