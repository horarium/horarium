//! Collection on macOS (`docs/architecture.md` §5).
//!
//! `MacCollector` reports the frontmost application, its window title and
//! document, the idle time, and whether the Mac is locked or asleep. Its sampling loop is in [`sampler`], written
//! against traits so that it is built and tested on every platform; the calls
//! into macOS are in the modules that exist only there.
//!
//! The crate also keeps the Stage 0 probe for check P1 (`docs/roadmap.md`),
//! the `horarium-macos-probe` binary.
//!
//! Window titles, document paths and URLs are untrusted input (I8). The
//! collector only passes them on; the probe and the example print them as JSON
//! strings with control characters removed.

mod options;
mod record;
mod run_error;
pub mod sampler;
mod session;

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
pub use record::{Browser, Record, browser, document_path, text, web_url};
pub use run_error::RunError;
pub use session::SessionEvent;
