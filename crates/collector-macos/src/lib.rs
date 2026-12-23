//! Collection on macOS (`docs/architecture.md` §5).
//!
//! `MacCollector` reports the frontmost application, its window title,
//! document and browser tab address, the idle time, and whether the Mac is
//! locked or asleep. Its sampling loop is in [`sampler`], written
//! against traits so that it is built and tested on every platform; the calls
//! into macOS are in the modules that exist only there.
//!
//! The crate also keeps the Stage 0 probe for check P1 (`docs/roadmap.md`),
//! the `horarium-macos-probe` binary.
//!
//! Window titles, document paths and URLs are untrusted input (I8). The
//! collector only passes them on; the probe and the `inputs` example print them as
//! JSON strings with control characters removed, and the `ax_tree` example
//! prints them masked unless asked otherwise.

pub mod ax_tree;
mod options;
mod record;
mod run_error;
pub mod sampler;
mod session;
mod tabs;
#[cfg(any(target_os = "macos", test))]
mod targets;

#[cfg(target_os = "macos")]
mod apple_events;
#[cfg(target_os = "macos")]
mod ax;
#[cfg(target_os = "macos")]
mod collector;
#[cfg(target_os = "macos")]
mod run_loop;

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "macos")]
pub use ax::request_accessibility;
#[cfg(target_os = "macos")]
pub use collector::MacCollector;
#[cfg(target_os = "macos")]
pub use run_loop::run_main_loop;

pub use options::{Options, USAGE, UsageError};
pub use record::{Browser, Record, browser, document_path, scriptable_browsers, text, web_url};
pub use run_error::RunError;
pub use sampler::{PolicyHandle, UnknownPrivate, UnknownPrivatePolicy};
pub use session::SessionEvent;
pub use tabs::{AeFailure, AppleEvents};
