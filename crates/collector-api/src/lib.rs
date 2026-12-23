//! The platform-independent side of activity collection
//! (`docs/architecture.md` §5).
//!
//! * [`Snapshot`] is what every collector reports; [`Input`] adds the explicit
//!   "nothing is recorded from here on" marker.
//! * [`Collector`] is the interface of a source of those inputs.
//! * [`Pause`] withholds the inputs for a set time or until resumed.
//! * [`Coalescer`] turns the inputs into closed [`RawSpan`]s.
//! * [`ReplayCollector`] reads a recorded stream from a file
//!   (`docs/formats/replay.md`), so that everything downstream of the
//!   collector builds and tests on Linux (§2, I6).
//!
//! Window titles, document paths and URLs are untrusted input (I8). This crate
//! only parses, trims and compares them.
//!
//! [`PrivacyFilter`] runs on every input before it reaches the coalescer
//! (ADR-0012). The coalescer applies no privacy rule itself.

mod coalesce;
mod collector;
mod pause;
mod privacy;
mod replay;
mod snapshot;

pub use coalesce::{Coalescer, CoalescerConfig, Content, OpenSpan, RawSpan, Timeline};
pub use collector::{
    Automation, BrowserAutomation, Collector, CollectorError, Permission, PermissionReport,
    PrivateUnknownBrowser, PrivateUnknownReason, SnapshotSink,
};
/// The exclusion list of the [`PrivacyFilter`] and the catalog it takes.
pub use horarium_catalog::{AppMethod, Catalog, Exclusions, Method, built_in_methods};
pub use pause::{Moment, Pause};
pub use privacy::PrivacyFilter;
pub use replay::{REPLAY_FORMAT, REPLAY_VERSION, ReplayCollector, ReplayError};
pub use snapshot::{
    AppRef, Input, MonotonicInstant, PresenceState, ReportedState, Signals, Snapshot,
};
/// The URL type of [`Snapshot::url`].
pub use url::Url;
