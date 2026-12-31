use crate::display::*;

#[derive(Debug, PartialEq)]
pub enum Effect {
    Local,
    Warp(Point),
    Enter,
    Remote,
    Return(Point),
}
pub struct Pointer {
    host: String,
    tiles: Vec<Tile>,
    current: usize,
    point: Point,
    last_local: Point,
}
impl Pointer {
    pub fn new(host: &str, tiles: Vec<Tile>, cursor: Point) -> Option<Self> {
        let (i, t) = tiles
            .iter()
            .enumerate()
            .filter(|(_, t)| t.peer == host)
            .min_by_key(|(_, t)| distance(t.native.clamp(cursor), cursor))?;
        let last_local = t.native.clamp(cursor);
        let point = (
            t.area.x + last_local.0 - t.native.x,
            t.area.y + last_local.1 - t.native.y,
        );
        Some(Self {
            host: host.into(),
            tiles,
            current: i,
            point,
            last_local,
        })
    }
    pub fn remote(&self) -> bool {
        self.tiles[self.current].peer != self.host
    }
    pub fn target(&self) -> (&str, &str, Point) {
        let t = &self.tiles[self.current];
        (&t.peer, &t.id, t.native_point(self.point))
    }
    pub fn home(&mut self) -> Point {
        let t = &self.tiles[self.current];
        if self.remote() {
            self.current = self
                .tiles
                .iter()
                .position(|s| s.peer == self.host && s.native.contains(self.last_local))
                .expect("origin exists in immutable route");
            let s = &self.tiles[self.current];
            self.point = (
                s.area.x + self.last_local.0 - s.native.x,
                s.area.y + self.last_local.1 - s.native.y,
            );
        } else {
            self.last_local = t.native_point(self.point)
        }
        self.last_local
    }
    /// Absolute Windows coordinates locally, deltas from the stationary anchor remotely.
    pub fn motion(&mut self, p: Point, drag: bool) -> Effect {
        self.motion_if_free(p, drag, || true)
    }
    /// Consult the host only for a proposed handoff, before changing the recipient.
    pub fn motion_if_free(&mut self, p: Point, drag: bool, free: impl FnOnce() -> bool) -> Effect {
        let remote = self.remote();
        let t = &self.tiles[self.current];
        let next = if remote {
            (self.point.0 + p.0, self.point.1 + p.1)
        } else {
            let mut a = (t.area.x + p.0 - t.native.x, t.area.y + p.1 - t.native.y);
            // Windows may clamp a proposed move to the final pixel.
            let repeated = a == self.point;
            if a.0 == t.area.x && (self.point.0 > a.0 || repeated) {
                a.0 -= 1
            }
            if a.1 == t.area.y && (self.point.1 > a.1 || repeated) {
                a.1 -= 1
            }
            if a.0 == t.area.right() - 1 && (self.point.0 < a.0 || repeated) {
                a.0 += 1
            }
            if a.1 == t.area.bottom() - 1 && (self.point.1 < a.1 || repeated) {
                a.1 += 1
            }
            a
        };
        if !remote {
            self.last_local = t.native.clamp(p)
        }
        let (i, point) = step(&self.tiles, self.current, next, drag);
        // Keep the normal local edge handling: a proposed move can land on
        // a Windows monitor excluded from the preset, requiring a warp.
        let (i, point) = if !remote && self.tiles[i].peer != self.host && !free() {
            (self.current, t.area.clamp(next))
        } else {
            (i, point)
        };

        self.current = i;
        self.point = point;
        if self.remote() {
            return if remote {
                Effect::Remote
            } else {
                Effect::Enter
            };
        }
        let landed = self.target().2;
        self.last_local = landed;
        if remote {
            Effect::Return(landed)
        } else if landed != p {
            Effect::Warp(landed)
        } else {
            Effect::Local
        }
    }
}
impl Pointer {
    fn origin(&self) -> &Tile {
        self.tiles
            .iter()
            .find(|t| t.peer == self.host && t.native.contains(self.last_local))
            .expect("origin")
    }
    pub fn anchor(&self) -> Point {
        let s = self.origin().native;
        (s.x + s.w / 2, s.y + s.h / 2)
    }
}
impl Pointer {
    pub fn clone_tiles(&self) -> Vec<Tile> {
        self.tiles.clone()
    }
    pub fn reconfigure(&mut self, tiles: Vec<Tile>) -> bool {
        let (peer, id, p) = self.target();
        // Windows can move the origin display while the client still owns input.
        // Preserve the return pixel on that display, even if another now covers it.
        let origin = self.origin();
        let home = tiles
            .iter()
            .find(|t| t.peer == self.host && t.id == origin.id)
            .map_or(self.last_local, |t| {
                t.native.clamp((
                    t.native.x + self.last_local.0 - origin.native.x,
                    t.native.y + self.last_local.1 - origin.native.y,
                ))
            });
        let Some(mut next) = Self::new(&self.host, tiles, home) else {
            return false;
        };
        let keep = if let Some((i, s)) = next
            .tiles
            .iter()
            .enumerate()
            .find(|(_, t)| t.peer == peer && t.id == id)
        {
            next.current = i;
            let old = self.tiles[self.current].native;
            next.point = s
                .area
                .clamp((s.area.x + p.0 - old.x, s.area.y + p.1 - old.y));
            if !next.remote() {
                next.last_local = next.target().2
            }
            true
        } else {
            false
        };
        *self = next;
        keep
    }
}
