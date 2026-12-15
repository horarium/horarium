//! The command layer (`docs/architecture.md` §10): the typed commands that the
//! UI, the CLI and MCP share. It is the only crate that reaches `store` (§12).
//!
//! [`Recorder`] takes the collector's inputs through the privacy filter into
//! the store, and answers [`Recorder::today`] and [`Recorder::status`]. The
//! user's controls are [`Recorder::pause`], [`Recorder::resume`] and
//! [`Recorder::forget_last`].
//!
//! [`load_exclusions`] reads the user's own exclusion list, which adds to the
//! built-in one (ADR-0012).
//!
//! A process that is not the recording app reads the database with
//! [`inspect`] and learns the app's state from its [`StatusFile`] (ADR-0015).
//!
//! The crate reads no clock for what it records or reports: a command takes
//! `now` from its caller. Only the wait of [`Recorder::forget_last`] for a busy
//! database is timed here. Window titles in the results are untrusted input
//! (I8).

mod controls;
mod exclusions_file;
mod reads;
mod recorder;
mod status_file;
mod viewer;

pub use controls::{ForgetError, Paused};
pub use exclusions_file::{ExclusionsFileError, exclusions_file_path, load_exclusions};
pub use horarium_collector_api::{Moment, MonotonicInstant};
pub use horarium_store::StoreError;
pub use reads::{App, Current, SILENT_AFTER, State, Status, Today, TodayRow, recording_line};
pub use recorder::Recorder;
pub use status_file::{
    Access, Automation, RecordingState, STALE_AFTER, STATUS_FILE_VERSION, StatusFile,
    StatusFileError, status_file_path,
};
pub use viewer::{Inspection, inspect};
