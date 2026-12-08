use std::error::Error;
use std::fmt;

use crate::Input;

/// Where a collector delivers its inputs, in the order they happened.
pub type SnapshotSink = Box<dyn FnMut(Input) + Send>;

/// A source of snapshots.
///
/// While the state is `Active`, idle or not, a collector reports at least
/// every 5 seconds even if nothing changed. That keeps the crash loss within
/// the limit of architecture §1, and the coalescer reads a longer silence as
/// time that was not observed
/// ([`CoalescerConfig::max_silence`](crate::CoalescerConfig)).
pub trait Collector {
    /// Starts delivering inputs to `sink`.
    ///
    /// # Errors
    ///
    /// [`CollectorError`] if collection cannot start.
    fn subscribe(&mut self, sink: SnapshotSink) -> Result<(), CollectorError>;

    /// What the system currently allows the collector to read.
    fn permissions(&self) -> PermissionReport;
}

/// The state of one system permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// Granted.
    Granted,
    /// Needed and not granted.
    Denied,
    /// This collector does not need it.
    NotRequired,
}

/// The permissions a collector depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PermissionReport {
    /// The one required permission on macOS (architecture §5).
    pub accessibility: Permission,
}

/// Why a collector could not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollectorError {
    /// A required permission is not granted.
    PermissionDenied,
    /// The system refused for another reason, described for a person.
    Unavailable(String),
}

impl fmt::Display for CollectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PermissionDenied => f.write_str("a required permission is not granted"),
            Self::Unavailable(reason) => write!(f, "collection is unavailable: {reason}"),
        }
    }
}

impl Error for CollectorError {}
