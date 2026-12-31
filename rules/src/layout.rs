use crate::display::*;
use std::collections::BTreeSet;

/// One present target. Only exclusions recorded by this session can be undone.
#[derive(Clone, Copy)]
pub struct Local<'a> {
    pub id: &'a str,
    pub active: bool,
    pub primary: bool,
    pub excluded: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Plan<'a> {
    Refuse,
    Unchanged,
    Apply { primary: &'a str, ids: Vec<&'a str> },
}

/// Presence comes from the current poll. The caller supplies only this PC's selection.
pub fn plan<'a>(screens: &[Local<'a>], selected: &[&str]) -> Plan<'a> {
    let wanted: BTreeSet<_> = selected.iter().copied().collect();
    if wanted.len() != selected.len() || wanted.contains("") {
        return Plan::Refuse;
    }
    let mut seen = BTreeSet::new();
    let mut current = BTreeSet::new();
    let mut next = BTreeSet::new();
    let mut primary = None;
    for s in screens {
        if s.id.is_empty() || !seen.insert(s.id) || (s.active && s.excluded) {
            return Plan::Refuse;
        }
        if s.primary && (!s.active || primary.replace(s.id).is_some()) {
            return Plan::Refuse;
        }
        if s.active {
            current.insert(s.id);
        }
        if (s.active || s.excluded) && wanted.contains(s.id) {
            next.insert(s.id);
        }
    }
    let (Some(primary), Some(&first)) = (primary, next.first()) else {
        return Plan::Refuse;
    };
    if next == current {
        return Plan::Unchanged;
    }
    Plan::Apply {
        primary: if next.contains(primary) {
            primary
        } else {
            first
        },
        ids: next.into_iter().collect(),
    }
}

pub fn effective(saved: &[Tile], find: impl Fn(&Tile) -> Option<Rect>) -> Vec<Tile> {
    let mut list: Vec<_> = saved
        .iter()
        .filter_map(|s| {
            let native = find(s)?;
            Some(Tile {
                native,
                area: Rect {
                    w: native.w,
                    h: native.h,
                    ..s.area
                },
                ..s.clone()
            })
        })
        .collect();
    if !list.iter().any(|t| t.peer == "local") || !list.iter().any(|t| t.peer != "local") {
        return vec![];
    }
    join(&mut list);
    list
}
/// Preserve all connected positions. Attach the nearest disconnected screen on a free edge.
pub fn join(tiles: &mut [Tile]) {
    let mut placed = vec![];
    let mut pending: Vec<_> = (0..tiles.len()).collect();
    while !pending.is_empty() {
        let (n, shift) = pending
            .iter()
            .enumerate()
            .map(|(n, &i)| {
                let r = tiles[i].area;
                let dest = snap(&placed, r);
                (n, (dest.x - r.x, dest.y - r.y))
            })
            .min_by_key(|(_, s)| distance((0, 0), *s))
            .unwrap();
        let mut group = vec![pending.remove(n)];
        let mut j = 0;
        while j < group.len() {
            let r = tiles[group[j]].area;
            pending.retain(|&k| {
                if tiles[k].area.touches(r) {
                    group.push(k);
                    false
                } else {
                    true
                }
            });
            j += 1;
        }
        for i in group {
            let r = &mut tiles[i].area;
            r.x += shift.0;
            r.y += shift.1;
            *r = snap(&placed, *r);
            placed.push(*r);
        }
    }
}
fn fits(base: &[Rect], r: Rect) -> bool {
    base.is_empty() || (!base.iter().any(|v| v.overlaps(r)) && base.iter().any(|v| v.touches(r)))
}
pub fn snap(base: &[Rect], r: Rect) -> Rect {
    if fits(base, r) {
        return r;
    }
    let mut options = vec![];
    for s in base {
        for x in [s.x - r.w, s.right()] {
            for y in [
                r.y.clamp(s.y - r.h + 1, s.bottom() - 1),
                s.y,
                s.bottom() - r.h,
            ] {
                options.push(Rect { x, y, ..r })
            }
        }
        for y in [s.y - r.h, s.bottom()] {
            for x in [
                r.x.clamp(s.x - r.w + 1, s.right() - 1),
                s.x,
                s.right() - r.w,
            ] {
                options.push(Rect { x, y, ..r })
            }
        }
    }
    options
        .into_iter()
        .filter(|a| fits(base, *a))
        .min_by_key(|a| distance((a.x, a.y), (r.x, r.y)))
        .expect("rightmost edge is free")
}
