//! The user's controls: pause, resume and "forget the last N minutes"
//! (architecture §5, "Privacy during collection").

use std::error::Error;
use std::fmt;
use std::thread;
use std::time::{Duration, Instant};

use horarium_collector_api::{Input, Moment, MonotonicInstant};
use horarium_model::{Interval, Timestamp, UtcInstant};
use horarium_store::StoreError;
use serde::Serialize;

use crate::Recorder;

/// The most minutes [`Recorder::forget_last`] takes: a day.
const MOST_MINUTES: u32 = 24 * 60;

/// How long [`Recorder::forget_last`] keeps trying while the database is read.
const BUSY_LIMIT: Duration = Duration::from_secs(30);

/// How long one attempt of the store waits for a reader before it gives up.
const STORE_WAIT: Duration = Duration::from_secs(5);

/// The first and the longest wait between two attempts.
const FIRST_BACKOFF: Duration = Duration::from_millis(100);
const LAST_BACKOFF: Duration = Duration::from_secs(2);

/// How a running pause ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Paused {
    /// By itself. This is the system time of the end as it was foreseen when
    /// the pause began; the pause itself is measured on the monotonic clock
    /// (ADR-0013).
    Until(UtcInstant),
    /// Only by [`Recorder::resume`].
    Indefinitely,
}

/// Why [`Recorder::forget_last`] failed.
#[derive(Debug)]
pub enum ForgetError {
    /// The number of minutes is not from 1 to 1440. Nothing was deleted.
    Minutes(u32),
    /// The store failed, so the deletion is not known to be complete; call
    /// again. [`StoreError::Busy`] means that another program kept reading the
    /// database for longer than the 30 seconds the command waits.
    Store(StoreError),
}

impl fmt::Display for ForgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Minutes(minutes) => write!(
                f,
                "cannot forget {minutes} minutes: choose from 1 to {MOST_MINUTES}"
            ),
            Self::Store(error) => write!(f, "the deletion is not complete: {error}"),
        }
    }
}

impl Error for ForgetError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Minutes(_) => None,
            Self::Store(error) => Some(error),
        }
    }
}

impl From<StoreError> for ForgetError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

fn between(start: UtcInstant, end: UtcInstant) -> Interval {
    Interval::new(start, end).expect("the start is not after the end")
}

impl Recorder {
    /// Pauses the recording until the first input read at `until` or later, a
    /// reading of the monotonic clock of the snapshots. Replaces the end of a
    /// pause already running. The open span ends at `now`.
    ///
    /// The pause is not stored: a restart ends it.
    ///
    /// # Errors
    ///
    /// As [`Recorder::record`]. The recorder is paused even then.
    pub fn pause(&mut self, now: &Moment, until: MonotonicInstant) -> Result<(), StoreError> {
        let left = until.checked_duration_since(now.mono).unwrap_or_default();
        let end = now.at.instant().checked_add(left);
        self.paused = Some(Paused::Until(end.unwrap_or(UtcInstant::MAX)));
        let gap = self.pause.pause_until(now.clone(), until);
        self.close(gap)
    }

    /// Pauses the recording until [`Recorder::resume`], otherwise as
    /// [`Recorder::pause`].
    ///
    /// # Errors
    ///
    /// As [`Recorder::pause`].
    pub fn pause_indefinitely(&mut self, now: &Moment) -> Result<(), StoreError> {
        self.paused = Some(Paused::Indefinitely);
        let gap = self.pause.pause_indefinitely(now.clone());
        self.close(gap)
    }

    /// The pause as [`Status::paused`](crate::Status) gives it, without reading
    /// the database: a failed read must not hide that nothing is recorded.
    #[must_use]
    pub fn paused(&self) -> Option<Paused> {
        self.paused
    }

    /// Ends the pause at `now`: the next input read from then on starts a new
    /// span. Does nothing if there is no pause.
    pub fn resume(&mut self, now: MonotonicInstant) {
        self.pause.resume(now);
        self.paused = None;
    }

    /// Deletes the last `minutes` of the recording, the open span included.
    /// This is the user's privacy action under I2 and cannot be undone. The
    /// next input starts a new span; one read before `now` and still on its way
    /// is dropped. A pause stays as it is.
    ///
    /// The range ends where the recorded timeline is at `now`. That is the
    /// system time, except after the system clock was set back: the timeline
    /// then runs ahead of it, going on with the monotonic clock (ADR-0013).
    /// So calling again, as after a failure, reaches no further back. After a
    /// restart only the end of the latest span is left of such a lead. After a
    /// jump forward the minutes are those of the system clock, so they can
    /// reach less far back in real time.
    ///
    /// While another program reads the database the call blocks, trying again
    /// for up to 30 seconds.
    ///
    /// # Errors
    ///
    /// [`ForgetError`].
    pub fn forget_last(&mut self, now: &Moment, minutes: u32) -> Result<(), ForgetError> {
        if !(1..=MOST_MINUTES).contains(&minutes) {
            return Err(ForgetError::Minutes(minutes));
        }
        self.forgotten_before = self.forgotten_before.max(Some(now.mono));
        // Ends the run, so that the timeline is not before anything held.
        self.store.finish()?;
        let end = self.store.timeline_at(now.at.instant(), now.mono);
        let start = end
            .checked_sub(Duration::from_mins(minutes.into()))
            .unwrap_or(UtcInstant::MIN);
        let deleted = self.delete(between(start, end));
        // The deletion left the store only the end of what remains. This gap
        // gives it the position back, so that no later span is put on deleted
        // or paused time.
        let kept = self.store.record(Input::Gap {
            at: Timestamp::new(end, now.at.zone().clone()),
            mono: now.mono,
            idle_for: now.idle_for,
        });
        deleted.and(kept)?;
        Ok(())
    }

    /// Gives the store the gap that starts a pause.
    fn close(&mut self, gap: Input) -> Result<(), StoreError> {
        self.recording = false;
        self.store.record(self.filter.apply(gap))
    }

    fn delete(&mut self, range: Interval) -> Result<(), StoreError> {
        let started = Instant::now();
        let mut backoff = FIRST_BACKOFF;
        loop {
            match self.store.delete_range(range) {
                // No attempt starts that could end after the limit.
                Err(StoreError::Busy) if started.elapsed() + backoff + STORE_WAIT <= BUSY_LIMIT => {
                    thread::sleep(backoff);
                    backoff = (backoff * 2).min(LAST_BACKOFF);
                }
                result => return result,
            }
        }
    }
}
