//! Pausing the recording (architecture §5, "Privacy during collection").

use horarium_model::Timestamp;
use std::time::Duration;

use crate::{Input, MonotonicInstant};

/// When a pause is asked for, as the collector's clocks read it. The crate
/// reads no clock, so the caller supplies it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moment {
    /// System time and time zone.
    pub at: Timestamp,
    /// Monotonic time, on the clock of the snapshots.
    pub mono: MonotonicInstant,
    /// Time since the last input from a person, as in
    /// [`Snapshot::idle_for`](crate::Snapshot::idle_for).
    pub idle_for: Duration,
}

#[derive(Clone, Copy, Debug)]
enum Until {
    Deadline(MonotonicInstant),
    Indefinite,
}

/// Sits between a [`Collector`](crate::Collector) and the
/// [`Coalescer`](crate::Coalescer) and withholds every input while paused.
///
/// Starting a pause returns an [`Input::Gap`], which must reach the coalescer:
/// it closes the open span at the pause time. Recording starts again with the
/// first snapshot passed on after the pause.
///
/// A deadline is a reading of the monotonic clock of the snapshots, so a jump
/// of the system clock does not move it. Sleep does not end a pause: a
/// deadline that passed during sleep takes effect at the first snapshot after
/// wake. Where the monotonic clock stops during sleep, the pause lasts that
/// much longer.
///
/// The state is not stored: a restart ends the pause.
#[derive(Clone, Debug, Default)]
pub struct Pause {
    until: Option<Until>,
}

impl Pause {
    /// Pauses until the first input read at `deadline` or later. Replaces the
    /// end of a pause already running.
    #[must_use = "the gap closes the open span; give it to the coalescer"]
    pub fn pause_until(&mut self, now: Moment, deadline: MonotonicInstant) -> Input {
        self.start(now, Until::Deadline(deadline))
    }

    /// Pauses until [`Pause::resume`].
    #[must_use = "the gap closes the open span; give it to the coalescer"]
    pub fn pause_indefinitely(&mut self, now: Moment) -> Input {
        self.start(now, Until::Indefinite)
    }

    /// Ends the pause at `now`. An input read before that and still on its way
    /// is withheld. Does nothing if there is no pause.
    pub fn resume(&mut self, now: MonotonicInstant) {
        self.until = self.until.map(|until| match until {
            Until::Deadline(deadline) => Until::Deadline(deadline.min(now)),
            Until::Indefinite => Until::Deadline(now),
        });
    }

    /// The input to pass on in place of `input`: none while paused.
    #[must_use]
    pub fn apply(&mut self, input: Input) -> Option<Input> {
        let mono = match &input {
            Input::Snapshot(snapshot) => snapshot.mono,
            Input::Gap { mono, .. } => *mono,
        };
        match self.until {
            Some(Until::Indefinite) => None,
            Some(Until::Deadline(deadline)) if mono < deadline => None,
            _ => {
                self.until = None;
                Some(input)
            }
        }
    }

    fn start(&mut self, now: Moment, until: Until) -> Input {
        self.until = Some(until);
        Input::Gap {
            at: now.at,
            mono: now.mono,
            idle_for: now.idle_for,
        }
    }
}
