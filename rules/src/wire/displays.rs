use super::{Display, valid_screens};
use crate::Role;
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub active: Vec<Display>,
    /// Present and disabled by this session. Never route input here.
    pub excluded: Vec<Display>,
}

impl Catalog {
    pub fn available(&self) -> Option<Vec<Display>> {
        if self.active.len() + self.excluded.len() > 64 {
            return None;
        }
        let all: Vec<_> = self.active.iter().chain(&self.excluded).cloned().collect();
        valid_screens(&all).then_some(all)
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub session: [u8; 16],
    pub revision: u64,
    /// Empty means release this client. Never request a zero-screen desktop.
    pub ids: Vec<String>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum DisplayFailure {
    Unavailable,
    Rejected,
    Mismatch,
    RecoveryUnavailable,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DisplayResult {
    pub session: [u8; 16],
    pub revision: u64,
    pub actual: Vec<Display>,
    pub failure: Option<DisplayFailure>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RequestState {
    Invalid,
    Unavailable,
    Stale,
    Repeat,
    New,
}

pub struct DisplaySession {
    role: Role,
    session: [u8; 16],
    last: Option<Selection>,
    answered: bool,
    unavailable: bool,
}

impl DisplaySession {
    pub fn new(role: Role, session: [u8; 16]) -> Self {
        Self {
            role,
            session,
            last: None,
            answered: false,
            unavailable: false,
        }
    }

    fn check(&self, request: &Selection, available: &[Display]) -> RequestState {
        if request.session != self.session || request.revision == 0 {
            return RequestState::Invalid;
        }
        if let Some(last) = &self.last {
            if request.revision < last.revision {
                return RequestState::Stale;
            }
            if request == last {
                return if self.unavailable {
                    RequestState::Unavailable
                } else {
                    RequestState::Repeat
                };
            }
            if request.revision == last.revision {
                return RequestState::Invalid;
            }
        }
        let ids = &request.ids;
        if !valid_screens(available)
            || ids.len() > 64
            || ids
                .iter()
                .enumerate()
                .any(|(i, id)| id.is_empty() || id.len() > 128 || ids[..i].contains(id))
        {
            return RequestState::Invalid;
        }
        if ids.iter().any(|id| !available.iter().any(|d| d.id == *id)) {
            return RequestState::Unavailable;
        }
        RequestState::New
    }

    pub fn issue(
        &mut self,
        revision: u64,
        ids: Vec<String>,
        available: &[Display],
    ) -> Option<Selection> {
        let request = Selection {
            session: self.session,
            revision,
            ids,
        };
        if self.role != Role::Host || self.check(&request, available) != RequestState::New {
            return None;
        }
        self.last = Some(request.clone());
        self.answered = false;
        Some(request)
    }

    pub fn receive(&mut self, request: &Selection, available: &[Display]) -> RequestState {
        if self.role != Role::Client {
            return RequestState::Invalid;
        }
        let state = self.check(request, available);
        if matches!(state, RequestState::New | RequestState::Unavailable) {
            self.last = Some(request.clone());
            self.unavailable = state == RequestState::Unavailable;
        }
        state
    }

    pub fn accept(&mut self, result: &DisplayResult) -> bool {
        let Some(last) = &self.last else { return false };
        if self.role != Role::Host
            || self.answered
            || result.session != self.session
            || result.revision != last.revision
            || !valid_screens(&result.actual)
        {
            return false;
        }
        if result.failure.is_none()
            && (result.actual.is_empty()
                || (!last.ids.is_empty()
                    && (result.actual.len() != last.ids.len()
                        || result.actual.iter().any(|d| !last.ids.contains(&d.id)))))
        {
            return false;
        }
        self.answered = true;
        true
    }
}
