use super::{latency::Latency, reconcile};
use crate::agents::Draft;
use std::time::Instant;

#[derive(Default, PartialEq)]
pub(super) enum Prompt {
    #[default]
    Unknown,
    Ready,
    Blocked,
}

#[derive(Default)]
enum Overlay {
    #[default]
    Idle,
    VisibleUntil(Instant),
    Deferred,
}

#[derive(Default)]
pub(super) struct Pending {
    pub(super) keys: String,
    pub(super) submitting: bool,
    overlay: Overlay,
    latency: Latency,
}

impl Pending {
    pub(super) fn deadline(&self) -> Option<Instant> {
        match self.overlay {
            Overlay::VisibleUntil(t) => Some(t),
            _ => None,
        }
    }

    pub(super) fn cancel(&mut self) {
        self.overlay = if self.keys.is_empty() {
            Overlay::Idle
        } else {
            Overlay::Deferred
        };
    }

    pub(super) fn push(&mut self, text: &str, submit: bool, now: Instant) -> bool {
        self.submitting = submit;
        if self.keys.is_empty() && !text.is_empty() {
            self.latency.start(now);
        }
        self.keys.push_str(text);
        if matches!(self.overlay, Overlay::Deferred) {
            return false;
        }
        if !self.keys.is_empty() {
            self.overlay = Overlay::VisibleUntil(self.latency.deadline(now));
        }
        true
    }

    pub(super) fn reconcile(
        &mut self,
        old: Option<&Draft>,
        current: &Draft,
        repainted: bool,
        now: Instant,
    ) {
        if self.submitting
            && current.text.is_empty()
            && current.prior.is_empty()
            && (repainted || old.is_some_and(|d| !d.text.is_empty() || !d.prior.is_empty()))
        {
            self.submitting = false;
            self.keys.clear();
        }
        if !self.keys.is_empty() {
            match old.and_then(|d| reconcile::acknowledged(d, current, &self.keys)) {
                Some(n) => {
                    if n > 0 {
                        self.latency.acknowledge(now);
                    }
                    self.keys.drain(..n);
                }
                None => self.keys.clear(),
            }
        }
        if self.keys.is_empty() {
            self.overlay = Overlay::Idle;
        }
    }
}
