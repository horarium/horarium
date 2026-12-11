//! The command layer (`docs/architecture.md` §10): the typed commands that the
//! UI, the CLI and MCP share. It is the only crate that reaches `store` (§12).
//!
//! [`Recorder`] takes the collector's inputs through the privacy filter into
//! the store, and answers [`Recorder::today`] and [`Recorder::status`].
//!
//! The crate reads no clock: a read takes `now` from its caller. Window titles
//! in the results are untrusted input (I8).

mod reads;
mod recorder;

pub use horarium_store::StoreError;
pub use reads::{App, Current, State, Status, Today, TodayRow};
pub use recorder::Recorder;
