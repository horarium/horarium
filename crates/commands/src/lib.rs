//! The command layer (`docs/architecture.md` §10): the typed commands that the
//! UI, the CLI and MCP share. It is the only crate that reaches `store` (§12).
//!
//! [`Recorder`] takes the collector's inputs through the privacy filter into
//! the store, and answers [`Recorder::today`] and [`Recorder::status`]. The
//! user's controls are [`Recorder::pause`], [`Recorder::resume`] and
//! [`Recorder::forget_last`].
//!
//! [`overview`], [`timeline`], [`activities`], [`totals`] and [`top`] are the
//! reads of the MCP server (ADR-0017); [`AuditLog`] is its audit file.
//!
//! [`load_exclusions`] reads the user's own exclusion list, which adds to the
//! built-in one (ADR-0012).
//!
//! [`load_browser_opt_in`] reads which browsers the person chose to record
//! although their private windows cannot be detected (ADR-0021).
//!
//! [`load_settings`] reads the user's settings file, where a person turns an
//! extraction method on for an application (ADR-0019).
//!
//! A process that is not the recording app reads the database with
//! [`inspect`] and learns the app's state from its [`StatusFile`] (ADR-0015).
//!
//! The crate reads no clock for what it records or reports: a command takes
//! `now` from its caller. Only the wait of [`Recorder::forget_last`] for a busy
//! database is timed here. Window titles in the results are untrusted input
//! (I8).

mod audit;
mod browser_opt_in;
mod clean;
mod controls;
mod exclusions_file;
mod private_file;
mod queries;
mod reads;
mod recorder;
mod settings_file;
mod status_file;
mod viewer;

pub use audit::{AuditEntry, AuditLog, Outcome, ROTATE_AT, audit_file_path};
pub use browser_opt_in::{
    BrowserOptIn, BrowserOptInError, browser_opt_in_path, load_browser_opt_in, save_browser_opt_in,
};
pub use clean::{plain, printable};
pub use controls::{ForgetError, Paused};
pub use exclusions_file::{ExclusionsFileError, exclusions_file_path, load_exclusions};
pub use horarium_collector_api::{Moment, MonotonicInstant};
pub use horarium_store::StoreError;
pub use queries::{
    ActivitiesPage, ActivityGroup, CurrentWindow, DEFAULT_LIMIT, DEFAULT_TOP, DateRange, DayTotal,
    MAX_DAYS, MAX_LIMIT, MAX_PAGE_BYTES, MAX_TOP, Overview, Page, QueryError, TimelineEntry,
    TimelinePage, TopBy, TopEntry, TopStats, TotalStats, Untrusted, activities, overview, timeline,
    top, totals,
};
pub use reads::{App, Current, SILENT_AFTER, State, Status, Today, TodayRow, recording_line};
pub use recorder::Recorder;
pub use settings_file::{
    EnabledMethod, Settings, SettingsFileError, load_settings, settings_file_path,
};
pub use status_file::{
    Access, Automation, RecordingState, STALE_AFTER, STATUS_FILE_VERSION, StatusFile,
    StatusFileError, status_file_path,
};
pub use viewer::{Inspection, inspect};
