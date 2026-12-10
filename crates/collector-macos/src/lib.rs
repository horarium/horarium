//! Collection on macOS (`docs/architecture.md` §5).
//!
//! For now this crate holds the Stage 0 probe for check P1 (`docs/roadmap.md`):
//! the `horarium-macos-probe` binary, which prints what it can read about the
//! focused window. The parts of it that need no system call live here, so they
//! are built and tested on every platform; the calls into macOS are in
//! `macos`.
//!
//! Window titles, document paths and URLs are untrusted input (I8). They are
//! only printed, as JSON strings with control characters removed.

mod options;
mod record;

#[cfg(target_os = "macos")]
pub mod macos;

pub use options::{Options, USAGE, UsageError};
pub use record::{Browser, Record, browser, document_path, text, web_url};
