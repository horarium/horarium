//! The command layer (`docs/architecture.md` §10): the typed commands that the
//! UI, the CLI and MCP share. It is the only crate that reaches `store` (§12).
//!
//! [`Recorder`] takes the collector's inputs through the privacy filter into
//! the store, and answers [`Recorder::today`] and [`Recorder::status`]. The
//! user's controls are [`Recorder::pause`], [`Recorder::resume`] and
//! [`Recorder::forget_last`].
//!
//! The crate reads no clock for what it records or reports: a command takes
//! `now` from its caller. Only the wait of [`Recorder::forget_last`] for a busy
//! database is timed here. Window titles in the results are untrusted input
//! (I8).

mod controls;
mod reads;
mod recorder;

pub use controls::{ForgetError, Paused};
pub use horarium_collector_api::{Moment, MonotonicInstant};
pub use horarium_store::StoreError;
pub use reads::{App, Current, State, Status, Today, TodayRow};
pub use recorder::Recorder;
