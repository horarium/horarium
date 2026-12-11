//! `status` and `today` for a process that does not record (ADR-0015).

use std::path::Path;

use horarium_model::{Timestamp, UtcInstant};
use horarium_store::StoreError;

use crate::reads::{around, summarize};
use crate::{Current, RecordingState, STALE_AFTER, Status, StatusFile, StatusFileError, Today};

/// What the database and the status file say at one moment.
#[derive(Debug)]
pub struct Inspection {
    /// The schema version of the database.
    pub schema: i64,
    /// As [`Recorder::today`](crate::Recorder::today).
    pub today: Today,
    /// The end of the newest span.
    pub newest_end: Option<UtcInstant>,
    /// The open span as last checkpointed.
    tail: Option<Current>,
}

impl Inspection {
    /// As [`Recorder::status`](crate::Recorder::status), as far as another
    /// process can tell. `recording` is what a fresh status file says.
    /// `current` is the latest checkpointed span with some length, so right
    /// after a change it is still the previous one; it is `None` when that
    /// span ended more than [`STALE_AFTER`] ago. `paused` is always `None`:
    /// the status file says whether the app is paused
    /// ([`RecordingState::Paused`]) but not until when.
    #[must_use]
    pub fn status(
        &self,
        now: &Timestamp,
        file: &Result<Option<StatusFile>, StatusFileError>,
    ) -> Status {
        let recording = matches!(file, Ok(Some(file))
            if file.is_fresh(now.instant()) && file.state == RecordingState::Recording);
        let still_open = self
            .newest_end
            .is_some_and(|end| now.instant().duration_since(end).unsigned_abs() <= STALE_AFTER);
        Status {
            recording,
            paused: None,
            current: self.tail.clone().filter(|_| recording && still_open),
            date: self.today.date,
            today_total: self.today.total,
        }
    }
}

/// Reads the database at `database` for the local date of `now`, without
/// changing it or creating a file.
///
/// # Errors
///
/// As [`horarium_store::read`].
pub fn inspect(database: &Path, now: &Timestamp) -> Result<Inspection, StoreError> {
    let date = now.local_date();
    let reading = horarium_store::read(database, around(date))?;
    let tail = reading.tail.map(|raw| {
        let since = raw.span.start().instant();
        let (app, window_title) = raw.content.map_or((None, None), |content| {
            (Some(content.app.into()), content.window_title)
        });
        Current {
            state: raw.state.into(),
            app,
            window_title,
            since,
            since_offset_seconds: raw.span.zone().offset_seconds_at(since),
        }
    });
    Ok(Inspection {
        schema: reading.schema,
        today: summarize(date, &reading.spans),
        newest_end: reading.newest_end,
        tail,
    })
}
