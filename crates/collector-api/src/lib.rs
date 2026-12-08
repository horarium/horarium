//! The platform-independent side of activity collection
//! (`docs/architecture.md` §5).
//!
//! * [`Snapshot`] is what every collector reports; [`Input`] adds the explicit
//!   "nothing is recorded from here on" marker.
//! * [`Collector`] is the interface of a source of those inputs.
//! * [`Coalescer`] turns the inputs into closed [`RawSpan`]s.
//! * [`ReplayCollector`] reads a recorded stream from a file
//!   (`docs/formats/replay.md`), so that everything downstream of the
//!   collector builds and tests on Linux (§2, I6).
//!
//! Window titles, document paths and URLs are untrusted input (I8). This crate
//! only stores and compares them.
//!
//! Privacy filters (private windows, exclusions, query string removal) run
//! before an input reaches the coalescer. This crate does not apply them. A
//! filter that drops an observation must send [`Input::Gap`] in its place.

mod coalesce;
mod collector;
mod replay;
mod snapshot;

pub use coalesce::{Coalescer, CoalescerConfig, Content, RawSpan};
pub use collector::{Collector, CollectorError, Permission, PermissionReport, SnapshotSink};
pub use replay::{REPLAY_FORMAT, REPLAY_VERSION, ReplayCollector, ReplayError};
pub use snapshot::{
    AppRef, Input, MonotonicInstant, PresenceState, ReportedState, Signals, Snapshot,
};
/// The URL type of [`Snapshot::url`].
pub use url::Url;
