//! Read-only CCD snapshot. Never derive preset identity from a source number.
use super::{Rect, stable_id, wide};
use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, BTreeSet};
use windows_sys::Win32::{
    Devices::Display::*,
    Foundation::{ERROR_INSUFFICIENT_BUFFER, LUID},
    Graphics::Gdi::DISPLAYCONFIG_PATH_ACTIVE,
};

#[cfg(test)]
mod tests;

type Endpoint = (i32, u32, u32);
fn endpoint(adapter: LUID, id: u32) -> Endpoint {
    (adapter.HighPart, adapter.LowPart, id)
}

#[derive(Clone)]
pub struct Active {
    pub source: Endpoint,
    pub rect: Rect,
    pub rotation: u32,
    pub refresh: (u32, u32),
    pub path_index: usize,
}
impl Active {
    pub fn primary(&self) -> bool {
        (self.rect.x, self.rect.y) == (0, 0)
    }
}

#[derive(Clone)]
struct Target {
    id: String,
    port: Endpoint,
    active: Option<Active>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Presence {
    Active,
    Disabled,
    Excluded,
    Absent,
}

#[derive(Default)]
pub struct Inventory {
    pub paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    pub modes: Vec<DISPLAYCONFIG_MODE_INFO>,
    pub active: BTreeMap<String, Active>,
    available: BTreeMap<String, Endpoint>,
}

impl Inventory {
    pub(super) fn same_targets(&self, other: &Self) -> bool {
        self.available == other.available
    }
    pub(super) fn matches(&self, screens: &[super::Display]) -> bool {
        let mut seen = BTreeSet::new();
        screens.len() == self.active.len()
            && screens.iter().all(|screen| {
                seen.insert(&screen.id)
                    && self.active.get(&screen.id).is_some_and(|mode| {
                        mode.rect == screen.rect && mode.rotation == screen.rotation
                    })
            })
    }

    pub fn state(&self, id: &str, excluded: &BTreeSet<String>) -> Presence {
        if self.active.contains_key(id) {
            Presence::Active
        } else if !self.available.contains_key(id) {
            Presence::Absent
        } else if excluded.contains(id) {
            Presence::Excluded
        } else {
            Presence::Disabled
        }
    }

    fn index(rows: Vec<Target>) -> Result<Self> {
        let mut snapshot = Self::default();
        let mut sources = BTreeSet::new();
        let mut ports = BTreeMap::new();
        for Target { id, port, active } in rows {
            // QDC_ALL_PATHS can offer several sources for the same target.
            ensure!(
                ports.entry(port).or_insert_with(|| id.clone()) == &id,
                "Ambiguous port"
            );
            ensure!(
                *snapshot.available.entry(id.clone()).or_insert(port) == port,
                "Ambiguous monitor"
            );
            if let Some(mode) = active {
                ensure!(sources.insert(mode.source), "Mirrored source");
                ensure!(
                    snapshot.active.insert(id, mode).is_none(),
                    "Duplicate target"
                );
            }
        }
        ensure!(
            snapshot.active.values().filter(|a| a.primary()).count() == 1,
            "Missing or ambiguous primary"
        );
        Ok(snapshot)
    }
}

fn target_id(path: &DISPLAYCONFIG_PATH_INFO) -> Result<String> {
    let t = path.targetInfo;
    let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
            adapterId: t.adapterId,
            id: t.id,
        },
        ..Default::default()
    };
    // The header is the first field of the full repr(C) target packet.
    let code = unsafe { DisplayConfigGetDeviceInfo((&raw mut name).cast()) };
    ensure!(code == 0, "Target name unavailable ({code})");
    stable_id(&wide(&name.monitorDevicePath)).context("Missing monitor identity")
}

fn active_mode(
    path: &DISPLAYCONFIG_PATH_INFO,
    modes: &[DISPLAYCONFIG_MODE_INFO],
    index: usize,
) -> Result<Active> {
    let s = path.sourceInfo;
    let t = path.targetInfo;
    let source = endpoint(s.adapterId, s.id);
    // QDC_ALL_PATHS without virtual-mode awareness selects the 32-bit index fields.
    let (src, dst) = unsafe { (s.Anonymous.modeInfoIdx, t.Anonymous.modeInfoIdx) };
    let src = modes.get(src as usize).context("Missing source mode")?;
    let dst = modes.get(dst as usize).context("Missing target mode")?;
    ensure!(
        src.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE
            && endpoint(src.adapterId, src.id) == source,
        "Wrong source mode"
    );
    ensure!(
        dst.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_TARGET
            && endpoint(dst.adapterId, dst.id) == endpoint(t.adapterId, t.id),
        "Wrong target mode"
    );
    let mode = unsafe { src.Anonymous.sourceMode };
    let mut rect = Rect {
        x: mode.position.x,
        y: mode.position.y,
        w: mode.width as i32,
        h: mode.height as i32,
    };
    // CCD describes the source surface before target rotation. GDI uses desktop axes.
    // Keep the underlying source mode intact for SetDisplayConfig and recovery.
    if matches!(
        t.rotation,
        DISPLAYCONFIG_ROTATION_ROTATE90 | DISPLAYCONFIG_ROTATION_ROTATE270
    ) {
        std::mem::swap(&mut rect.w, &mut rect.h);
    }
    ensure!(
        rect.valid() && (1..=4).contains(&t.rotation),
        "Invalid display mode"
    );
    Ok(Active {
        source,
        rect,
        rotation: (t.rotation - DISPLAYCONFIG_ROTATION_IDENTITY) as u32,
        refresh: (t.refreshRate.Numerator, t.refreshRate.Denominator),
        path_index: index,
    })
}

pub fn inventory() -> Result<Inventory> {
    for _ in 0..3 {
        let (mut n, mut m) = (0, 0);
        let code = unsafe { GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &mut n, &mut m) };
        ensure!(
            code == 0 && n > 0 && m > 0,
            "No display configuration ({code})"
        );
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); n as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); m as usize];
        // Windows may change the topology between sizing and reading.
        let code = unsafe {
            QueryDisplayConfig(
                QDC_ALL_PATHS,
                &mut n,
                paths.as_mut_ptr(),
                &mut m,
                modes.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        if code == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        ensure!(code == 0, "Display query failed ({code})");
        paths.truncate(n as usize);
        modes.truncate(m as usize);
        let mut rows = vec![];
        for (index, path) in paths.iter().enumerate() {
            let t = path.targetInfo;
            let active = path.flags & DISPLAYCONFIG_PATH_ACTIVE != 0;
            if t.targetAvailable == 0 {
                ensure!(!active, "Display disconnected during query");
                continue;
            }
            rows.push(Target {
                id: target_id(path)?,
                port: endpoint(t.adapterId, t.id),
                active: active
                    .then(|| active_mode(path, &modes, index))
                    .transpose()?,
            });
        }
        let mut snapshot = Inventory::index(rows)?;
        // A hot-plug or a different interface name must never produce a partial selection.
        let screens = super::enumerate();
        // A rotated source may already be reported in desktop orientation.
        // Reconcile only a pure width/height exchange on the same target.
        for screen in &screens {
            if let Some(a) = snapshot.active.get_mut(&screen.id)
                && matches!(a.rotation, 1 | 3)
                && (a.rect.w, a.rect.h) == (screen.rect.h, screen.rect.w)
            {
                std::mem::swap(&mut a.rect.w, &mut a.rect.h);
            }
        }
        ensure!(snapshot.matches(&screens), "CCD and GDI disagree");
        snapshot.paths = paths;
        snapshot.modes = modes;
        return Ok(snapshot);
    }
    bail!("Display configuration is changing")
}
