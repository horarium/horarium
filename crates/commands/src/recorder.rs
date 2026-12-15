use std::path::Path;

use horarium_collector_api::{
    Catalog, CoalescerConfig, Exclusions, Input, MonotonicInstant, Pause, PrivacyFilter,
    ReportedState,
};
use horarium_model::UtcInstant;
use horarium_store::{Store, StoreError};

use crate::Paused;

/// The last input the recorder took.
///
/// A snapshot leaves the observation open, so another report is due within
/// the heartbeat limit. That includes a snapshot the privacy filter withholds:
/// the collector is still sampling. Idle is still an active snapshot; the
/// coalescer derives idleness, and the collector keeps reporting. A gap closes
/// the observation, and so does a locked or asleep snapshot: the collector
/// does not report again until the session is active (architecture §1, the
/// collector contract). The collector sends one gap when nothing is in front
/// and then stops, so nothing further is due.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LastInput {
    /// When the collector observed it.
    pub at: UtcInstant,
    /// Nothing further is due: a gap, or a locked or asleep snapshot.
    pub closes: bool,
}

/// Records the collector's stream into one database and reads it back.
///
/// Every input of the collector passes the pause and then the [`PrivacyFilter`]
/// before the store sees it; there is no other way in for one. The controls give
/// the store gaps of their own, which record nothing.
///
/// Call [`Recorder::finish`] on shutdown. Dropping a recorder without it loses
/// what a crash would lose.
#[derive(Debug)]
pub struct Recorder {
    pub(crate) store: Store,
    pub(crate) filter: PrivacyFilter,
    pub(crate) recording: bool,
    /// The last input that was taken. Silence is measured from a snapshot;
    /// a closing gap means nothing further is due. The crate reads no clock:
    /// the time is the input's own.
    pub(crate) last_input: Option<LastInput>,
    pub(crate) pause: Pause,
    /// What [`Recorder::status`] says about the pause.
    pub(crate) paused: Option<Paused>,
    /// Inputs read before this belong to time that was deleted.
    pub(crate) forgotten_before: Option<MonotonicInstant>,
}

impl Recorder {
    /// Opens the database at `path`, as [`Store::open`] does.
    ///
    /// `catalog` says which query parameters of a site are kept. The built-in
    /// exclusion list always applies; `exclusions` can only add to it.
    ///
    /// # Errors
    ///
    /// As [`Store::open`].
    pub fn open(
        path: impl AsRef<Path>,
        config: CoalescerConfig,
        catalog: Catalog,
        exclusions: Exclusions,
    ) -> Result<Self, StoreError> {
        let mut excluded = Exclusions::built_in();
        excluded.extend(exclusions);
        Ok(Self {
            store: Store::open(path, config)?,
            filter: PrivacyFilter::new(catalog, excluded),
            recording: false,
            last_input: None,
            pause: Pause::default(),
            paused: None,
            forgotten_before: None,
        })
    }

    /// Filters the next input and stores what follows from it. While paused,
    /// and for an input read before the last [`Recorder::forget_last`], it does
    /// nothing.
    ///
    /// # Errors
    ///
    /// As [`Store::record`]. After [`StoreError::TimeOutOfRange`] the input
    /// was not taken. After any other error it was: the store holds it in
    /// memory and writes it with the next call, so the recorder is recording.
    pub fn record(&mut self, input: Input) -> Result<(), StoreError> {
        let (at, mono, closes) = match &input {
            Input::Snapshot(snapshot) => (
                snapshot.at.instant(),
                snapshot.mono,
                // Listed one by one, so a new state is a decision here.
                match snapshot.state {
                    ReportedState::Active => false,
                    ReportedState::Locked | ReportedState::Asleep => true,
                },
            ),
            Input::Gap { at, mono, .. } => (at.instant(), *mono, true),
        };
        if self
            .forgotten_before
            .is_some_and(|forgotten| mono < forgotten)
        {
            return Ok(());
        }
        let Some(input) = self.pause.apply(input) else {
            return Ok(());
        };
        // An input passed on is the proof that a pause with a deadline ended.
        self.paused = None;
        let result = self.store.record(self.filter.apply(input));
        if !matches!(result, Err(StoreError::TimeOutOfRange)) {
            self.recording = true;
            // Judged on what the collector sent. The filter turns a withheld
            // snapshot into a gap afterwards; that snapshot was still a heartbeat.
            self.last_input = Some(LastInput { at, closes });
        }
        result
    }

    /// Ends the run and writes everything still held. A later
    /// [`Recorder::record`] starts a new run.
    ///
    /// # Errors
    ///
    /// As [`Store::finish`]. The run has ended even then: what it held stays
    /// in memory and is written by the next [`Recorder::record`] or
    /// [`Recorder::finish`], so the recorder counts as not recording.
    pub fn finish(&mut self) -> Result<(), StoreError> {
        self.recording = false;
        self.store.finish()
    }
}
