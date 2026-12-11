use std::path::Path;

use horarium_collector_api::{
    Catalog, CoalescerConfig, Exclusions, Input, MonotonicInstant, Pause, PrivacyFilter,
};
use horarium_store::{Store, StoreError};

use crate::Paused;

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
        let mono = match &input {
            Input::Snapshot(snapshot) => snapshot.mono,
            Input::Gap { mono, .. } => *mono,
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
