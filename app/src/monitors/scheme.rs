//! Build the temporary CCD graph from an immutable, validated snapshot.
use super::{Inventory, inventory};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use switchly_rules::display::Rect;
use windows_sys::Win32::Devices::Display::*;

#[cfg(test)]
pub(crate) mod tests;

type Mode = (Rect, u32, (u32, u32));
pub(super) struct Scheme {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
    expected: BTreeMap<String, Mode>,
}

impl Scheme {
    pub(super) fn build(original: &Inventory, ids: &[&str], primary: &str) -> Result<Self> {
        ensure!(ids.contains(&primary), "Missing primary");
        let origin = original
            .active
            .get(primary)
            .context("Inactive primary")?
            .rect;
        let mut scheme = Self {
            paths: vec![],
            modes: vec![],
            expected: BTreeMap::new(),
        };
        let mut selected = ids
            .iter()
            .map(|id| Ok((*id, original.active.get(*id).context("Inactive target")?)))
            .collect::<Result<Vec<_>>>()?;
        selected.sort_by_key(|(_, a)| a.path_index);
        for (id, a) in selected {
            let mut rect = a.rect;
            rect.x -= origin.x;
            rect.y -= origin.y;
            ensure!(
                rect.valid()
                    && scheme
                        .expected
                        .insert(id.into(), (rect, a.rotation, a.refresh))
                        .is_none(),
                "Invalid target"
            );
            // Inventory verified both indices, endpoint ids and mode types at acquisition.
            let mut path = original.paths[a.path_index];
            let (mut source, target) = unsafe {
                (
                    original.modes[path.sourceInfo.Anonymous.modeInfoIdx as usize],
                    original.modes[path.targetInfo.Anonymous.modeInfoIdx as usize],
                )
            };
            let mut mode = unsafe { source.Anonymous.sourceMode };
            mode.position = windows_sys::Win32::Foundation::POINTL {
                x: rect.x,
                y: rect.y,
            };
            source.Anonymous.sourceMode = mode;
            path.sourceInfo.Anonymous.modeInfoIdx = scheme.modes.len() as u32;
            path.targetInfo.Anonymous.modeInfoIdx = scheme.modes.len() as u32 + 1;
            scheme.modes.extend([source, target]);
            scheme.paths.push(path);
        }
        Ok(scheme)
    }

    pub(super) fn matches(&self, actual: &Inventory) -> bool {
        actual.active.len() == self.expected.len()
            && actual
                .active
                .iter()
                .all(|(id, a)| self.expected.get(id) == Some(&(a.rect, a.rotation, a.refresh)))
    }

    pub(super) fn submit(
        &self,
        mut call: impl FnMut(u32) -> i32,
        poll: impl FnOnce() -> Result<Inventory>,
    ) -> Result<(), &'static str> {
        for (flag, stage) in [(SDC_VALIDATE, "validate"), (SDC_APPLY, "apply")] {
            let code = call(SDC_USE_SUPPLIED_DISPLAY_CONFIG | flag);
            if code != 0 {
                return Err(stage);
            }
        }
        if !self.matches(&poll().map_err(|_| "inventory")?) {
            return Err("mismatch");
        }
        Ok(())
    }
}

impl Scheme {
    pub(super) fn apply(&self) -> Result<(), &'static str> {
        self.submit(
            |flags| unsafe {
                SetDisplayConfig(
                    self.paths.len() as u32,
                    self.paths.as_ptr(),
                    self.modes.len() as u32,
                    self.modes.as_ptr(),
                    flags,
                )
            },
            inventory,
        )
    }
}

/// The stock guests have one output. Exercise only its unchanged mode.
pub fn guest_probe() -> Result<(), &'static str> {
    let before = inventory().map_err(|_| "inventory")?;
    if before.active.len() != 1 {
        return Err("inventory");
    }
    let id = before.active.keys().next().unwrap();
    let scheme = Scheme::build(&before, &[id], id).map_err(|_| "inventory")?;
    if !scheme.matches(&before) {
        return Err("mismatch");
    }
    scheme.apply()
}
