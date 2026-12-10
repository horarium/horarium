//! Whether the session is in front of a person: sleep, screen lock and fast
//! user switching (`docs/architecture.md` §5).

use horarium_collector_api::ReportedState;

/// A notification of the system about the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// The computer is about to sleep.
    WillSleep,
    /// The computer woke up.
    DidWake,
    /// The screen was locked.
    ScreenLocked,
    /// The screen was unlocked.
    ScreenUnlocked,
    /// Another user's session came to the front.
    Resigned,
    /// This session is in front again.
    BecameActive,
}

/// Sleep, lock and user switch overlap: a locked Mac sleeps and wakes still
/// locked. So each is remembered by itself.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Session {
    asleep: bool,
    locked: bool,
    switched_out: bool,
}

impl Session {
    pub(crate) fn apply(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::WillSleep => self.asleep = true,
            SessionEvent::DidWake => self.asleep = false,
            SessionEvent::ScreenLocked => self.locked = true,
            // A person unlocked the screen, so the computer is awake, even if
            // the wake notification is late or lost.
            SessionEvent::ScreenUnlocked => {
                self.asleep = false;
                self.locked = false;
            }
            SessionEvent::Resigned => self.switched_out = true,
            // A person logged in to come back. A lock notification from
            // before the switch may never get its unlock.
            SessionEvent::BecameActive => *self = Self::default(),
        }
    }

    pub(crate) fn state(self) -> ReportedState {
        if self.asleep {
            ReportedState::Asleep
        } else if self.locked || self.switched_out {
            ReportedState::Locked
        } else {
            ReportedState::Active
        }
    }
}
