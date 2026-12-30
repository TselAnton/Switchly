//! Local helper model. A single owner serializes requests and disconnects.
//! A session token must never be reused while a previous owner can signal.

#[derive(Clone)]
pub struct Checkpoint<T> {
    pub session: u128,
    pub original: T,
}

/// The model assumes readable snapshots and atomic checkpoint updates.
/// A real adapter must stop before invoking these rules on an unreadable state.
pub trait System {
    type Snapshot: Eq;
    fn read(&self) -> Self::Snapshot;
    fn checkpoint(&self) -> Option<Checkpoint<Self::Snapshot>>;
    fn save(&mut self, checkpoint: Option<Checkpoint<Self::Snapshot>>) -> bool;
    fn apply(&mut self, target: &Self::Snapshot) -> bool;
}

#[derive(Debug, Eq, PartialEq)]
pub enum Outcome {
    Unchanged,
    Applied,
    Blocked,
    Restored,
    Pending,
}

pub fn change<S: System>(
    system: &mut S,
    session: u128,
    target: &S::Snapshot,
    mut connected: impl FnMut() -> bool,
) -> Outcome {
    let saved = system.checkpoint();
    if saved.as_ref().is_some_and(|s| s.session != session) {
        return Outcome::Blocked;
    }
    if !connected() {
        return if saved.is_some() {
            recover(system, session)
        } else {
            Outcome::Blocked
        };
    }
    let original = system.read();
    if &original == target {
        return Outcome::Unchanged;
    }
    if saved.is_none() && !system.save(Some(Checkpoint { session, original })) {
        return Outcome::Blocked;
    }
    let applied = system.apply(target);
    if !connected() {
        return recover(system, session);
    }
    if applied && &system.read() == target {
        Outcome::Applied
    } else {
        Outcome::Blocked
    }
}

/// A stale notification must not touch another session's checkpoint.
pub fn recover(system: &mut impl System, session: u128) -> Outcome {
    let Some(saved) = system.checkpoint().filter(|s| s.session == session) else {
        return Outcome::Unchanged;
    };
    if system.read() != saved.original
        && (!system.apply(&saved.original) || system.read() != saved.original)
    {
        return Outcome::Pending;
    }
    if system.save(None) {
        Outcome::Restored
    } else {
        Outcome::Pending
    }
}
