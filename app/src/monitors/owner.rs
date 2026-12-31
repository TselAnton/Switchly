//! A per-user, per-session display owner. The anonymous pipe is the lease.
//! Windows closes the writer even if the UI process is terminated.
use super::{Display, Inventory, Presence, enumerate, inventory, scheme::Scheme};
use anyhow::{Result, ensure};
use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
    time::Duration,
};
use switchly_rules::{
    layout::{Local, Plan, plan},
    wire::{Catalog, DisplayFailure as Failure},
};

struct Lease {
    original: Inventory,
    screens: Vec<Display>,
    expected: Scheme,
}

impl Lease {
    fn open(original: Inventory, screens: Vec<Display>) -> Result<Self> {
        ensure!(original.matches(&screens));
        let expected = baseline(&original)?;
        Ok(Self {
            original,
            screens,
            expected,
        })
    }

    fn next(&self, now: &Inventory, selected: &[String]) -> Result<Option<Scheme>> {
        ensure!(self.expected.matches(now) && self.original.same_targets(now));
        if selected.is_empty() {
            return Ok(Some(baseline(&self.original)?));
        }
        let screens: Vec<_> = self
            .original
            .active
            .keys()
            .map(|id| {
                let current = now.active.get(id);
                Local {
                    id,
                    active: current.is_some(),
                    primary: current.is_some_and(|a| a.primary()),
                    excluded: current.is_none(),
                }
            })
            .collect();
        let wanted: Vec<_> = selected.iter().map(String::as_str).collect();
        match plan(&screens, &wanted) {
            Plan::Apply { primary, ids } if ids.len() == wanted.len() => {
                Scheme::build(&self.original, &ids, primary).map(Some)
            }
            Plan::Unchanged if wanted.len() == now.active.len() => Ok(None),
            _ => anyhow::bail!("Selection unavailable"),
        }
    }

    fn catalog(&self, now: &Inventory) -> Catalog {
        let owned: BTreeSet<_> = self.original.active.keys().cloned().collect();
        Catalog {
            active: enumerate(),
            excluded: self
                .screens
                .iter()
                .filter(|d| now.state(&d.id, &owned) == Presence::Excluded)
                .cloned()
                .collect(),
        }
    }
}

fn baseline(inv: &Inventory) -> Result<Scheme> {
    let ids: Vec<_> = inv.active.keys().map(String::as_str).collect();
    let primary = inv
        .active
        .iter()
        .find(|(_, a)| a.primary())
        .ok_or_else(|| anyhow::anyhow!("No primary"))?;
    Scheme::build(inv, &ids, primary.0)
}

#[derive(Default)]
struct Owner {
    lease: Option<Lease>,
}

impl Owner {
    fn change(&mut self, ids: &[String]) -> Result<(), Failure> {
        if ids.is_empty() && self.lease.is_none() {
            return Ok(());
        }
        let now = inventory().map_err(|_| Failure::Unavailable)?;
        if self.lease.is_none() {
            self.lease = Some(
                Lease::open(inventory().map_err(|_| Failure::Unavailable)?, enumerate())
                    .map_err(|_| Failure::Unavailable)?,
            );
        }
        let lease = self.lease.as_mut().unwrap();
        if !lease.expected.matches(&now) || !lease.original.same_targets(&now) {
            // Manual edits and hot plugs take precedence. Never replay a stale graph.
            self.lease = None;
            return Err(Failure::Mismatch);
        }
        if let Some(target) = lease.next(&now, ids).map_err(|_| Failure::Unavailable)?
            && !target.matches(&now)
        {
            if let Err(stage) = target.apply() {
                if matches!(stage, "validate" | "apply") {
                    return Err(Failure::Rejected);
                }
                // The driver accepted our change but could not confirm its exact result.
                // Only attempt rollback with the same physical targets.
                if let Ok(actual) = inventory()
                    && lease.original.same_targets(&actual)
                    && let Ok(original) = baseline(&lease.original)
                    && original.apply().is_ok()
                {
                    self.lease = None;
                } else {
                    lease.expected = target;
                }
                return Err(Failure::Mismatch);
            }
            lease.expected = target;
        }
        if ids.is_empty() {
            self.lease = None;
        }
        Ok(())
    }

    fn inspect(&self) -> Catalog {
        if let Some(lease) = &self.lease
            && let Ok(now) = inventory()
        {
            return lease.catalog(&now);
        }
        Catalog {
            active: enumerate(),
            excluded: vec![],
        }
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        for _ in 0..4 {
            if self.lease.is_none() || self.change(&[]).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

pub const FLAG: &str = "--display-owner";

pub fn run() -> Result<()> {
    use windows_sys::{
        Win32::{Foundation::*, System::Threading::CreateMutexW},
        w,
    };
    // Serialize recovery of a previous instance with startup of a new one.
    let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, w!("Local\\Switchly.DisplayOwner")) };
    ensure!(!mutex.is_null() && unsafe { GetLastError() } != ERROR_ALREADY_EXISTS);
    let mut owner = Owner::default();
    let mut output = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let command: Option<Vec<String>> = serde_json::from_str(&line?)?;
        let failure = if let Some(ids) = command {
            ensure!(ids.len() <= 64 && ids.iter().all(|id| id.len() <= 128));
            owner.change(&ids).err()
        } else {
            None
        };
        serde_json::to_writer(&mut output, &(owner.inspect(), failure))?;
        writeln!(output)?;
        output.flush()?;
    }
    Ok(())
}

pub struct Helper {
    process: Child,
    output: BufReader<ChildStdout>,
}
impl Helper {
    pub fn start() -> Result<Self> {
        use std::os::windows::process::CommandExt;
        let mut process = Command::new(std::env::current_exe()?)
            .arg(FLAG)
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let output = BufReader::new(process.stdout.take().unwrap());
        Ok(Self { process, output })
    }
    pub fn request(&mut self, selected: Option<&[String]>) -> Result<(Catalog, Option<Failure>)> {
        let input = self.process.stdin.as_mut().unwrap();
        serde_json::to_writer(&mut *input, &selected)?;
        writeln!(input)?;
        input.flush()?;
        let mut line = String::new();
        ensure!(self.output.read_line(&mut line)? > 0);
        Ok(serde_json::from_str(&line)?)
    }
}
impl Drop for Helper {
    fn drop(&mut self) {
        self.process.stdin.take();
        let _ = self.process.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitors::scheme::tests::sample;

    fn initial() -> Lease {
        let original = sample();
        let screens = original
            .active
            .iter()
            .enumerate()
            .map(|(i, (id, a))| Display {
                id: id.clone(),
                rect: a.rect,
                number: i as u32 + 1,
                rotation: a.rotation,
                dpi: 96,
            })
            .collect();
        Lease::open(original, screens).unwrap()
    }

    #[test]
    fn reselect_excluded_then_restore_first_primary_and_modes() {
        let mut lease = initial();
        let mut now = sample();
        assert!(
            lease
                .next(&now, &["b".into(), "c".into()])
                .unwrap()
                .is_none()
        );
        lease.expected = lease.next(&now, &["c".into()]).unwrap().unwrap();
        now.active.remove("b");
        now.active.get_mut("c").unwrap().rect.x = 0;
        assert!(lease.expected.matches(&now));
        let mut both = sample();
        both.active.get_mut("b").unwrap().rect.x += 1080;
        both.active.get_mut("c").unwrap().rect.x = 0;
        lease.expected = lease
            .next(&now, &["b".into(), "c".into()])
            .unwrap()
            .unwrap();
        assert!(lease.expected.matches(&both));
        assert!(lease.next(&both, &[]).unwrap().unwrap().matches(&sample()));
    }

    #[test]
    fn stale_restore_and_unavailable_displays_are_refused() {
        let lease = initial();
        let mut actual = sample();
        for ids in [
            vec!["initially-disabled".into()],
            vec!["b".into(), "b".into()],
            vec!["b".into(), "unknown".into()],
        ] {
            assert!(lease.next(&actual, &ids).is_err());
        }
        actual.active.get_mut("c").unwrap().rect.y = 10;
        assert!(lease.next(&actual, &[]).is_err());
        assert!(lease.next(&actual, &["b".into()]).is_err());
    }
}
