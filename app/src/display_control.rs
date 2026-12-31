//! One serial driver queue per Windows desktop. Never run CCD calls on QUIC or UI threads.
use crate::monitors::{enumerate, owner::Helper};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::thread::{self, JoinHandle};
use switchly_rules::wire::{Catalog, DisplayFailure, Selection};

pub type Reply = (String, usize, Selection);
pub struct Change {
    pub ids: Option<Vec<String>>, // None = poll, [] = release
    pub reply: Option<Reply>,
}
pub struct Outcome {
    pub change: Change,
    pub catalog: Catalog,
    pub failure: Option<DisplayFailure>,
}

pub struct Worker {
    send: Option<Sender<Change>>,
    recv: Receiver<Outcome>,
    task: Option<JoinHandle<()>>,
    queued: Option<Change>,
    busy: bool,
}

impl Worker {
    pub fn native() -> std::io::Result<Self> {
        let mut helper = None;
        Self::start(move |ids| {
            if helper.is_none() && ids.is_some_and(|v| !v.is_empty()) {
                helper = Helper::start().ok();
            }
            if let Some(process) = &mut helper {
                let result = process.request(ids);
                if result.is_err() || ids == Some(&[]) && matches!(result, Ok((_, None))) {
                    helper = None;
                }
                return result.unwrap_or_else(|_| {
                    (
                        Catalog {
                            active: enumerate(),
                            excluded: vec![],
                        },
                        Some(DisplayFailure::RecoveryUnavailable),
                    )
                });
            }
            let failed = ids.is_some_and(|v| !v.is_empty());
            (
                Catalog {
                    active: enumerate(),
                    excluded: vec![],
                },
                failed.then_some(DisplayFailure::RecoveryUnavailable),
            )
        })
    }

    pub fn start(
        mut driver: impl FnMut(Option<&[String]>) -> (Catalog, Option<DisplayFailure>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (send, commands) = bounded::<Change>(1);
        let (out, recv) = bounded(1);
        let task = thread::Builder::new()
            .name("display-owner".into())
            .spawn(move || {
                while let Ok(change) = commands.recv() {
                    let (catalog, failure) = driver(change.ids.as_deref());
                    if out
                        .send(Outcome {
                            change,
                            catalog,
                            failure,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(Self {
            send: Some(send),
            recv,
            task: Some(task),
            queued: None,
            busy: false,
        })
    }
    pub fn request(&mut self, change: Change) {
        if self.busy {
            if change.ids.is_some() {
                self.queued = Some(change);
            }
        } else {
            self.busy = self.send.as_ref().unwrap().try_send(change).is_ok();
        }
    }
    pub fn poll(&mut self) -> Option<Outcome> {
        let result = self.recv.try_recv().ok()?;
        self.busy = false;
        if let Some(next) = self.queued.take() {
            self.request(next);
        }
        Some(result)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.send.take();
        // Dropping the driver's stdin asks the owner to restore before update/exit.
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}
