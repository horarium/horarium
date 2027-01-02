use std::error::Error;
use std::fmt;

use crate::{Input, Moment};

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

    /// The clocks of the collector as they read now: the system time and zone,
    /// the monotonic clock of the snapshots it sends, and the time since the
    /// last input from a person. The app needs it to pause or to forget time
    /// on the clock the collector uses. `None` for a collector with no clock of
    /// its own, which cannot be paused from outside. A replay answers with the
    /// clocks of its last input, and `None` only when it is empty.
    fn moment(&self) -> Option<Moment> {
        None
    }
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

/// Whether the collector may ask a browser for its address (macOS
/// Automation, granted for each browser separately).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Automation {
    /// Granted.
    Granted,
    /// Declined.
    Denied,
    /// The system will ask the first time the browser is read.
    NotDetermined,
    /// There is no such browser on this computer.
    NotInstalled,
    /// The system cannot tell now, because the browser is not running.
    Unknown,
}

/// The Automation state of one browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserAutomation {
    /// The bundle identifier of the browser.
    pub bundle_id: String,
    /// Its state.
    pub state: Automation,
}

/// Why a browser's private windows cannot be told apart from ordinary ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrivateUnknownReason {
    /// The browser gives no sign whether a window is private.
    NoSignal,
    /// The browser could tell, but the person declined Automation for it.
    AutomationDeclined,
    /// Automation cannot be read now, because the browser is not running, and
    /// the person opted the browser in: it counts as one whose Automation may
    /// be declined.
    AutomationUnknown,
}

/// A browser whose private windows the collector cannot detect, so that
/// recording its titles is a choice of the person (ADR-0021).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivateUnknownBrowser {
    /// The bundle identifier of the browser.
    pub bundle_id: String,
    /// Why the private state is unknown.
    pub reason: PrivateUnknownReason,
    /// Whether the running policy records its windows, private ones included.
    /// For [`PrivateUnknownReason::AutomationUnknown`] this is only the policy:
    /// whether it takes effect depends on the Automation the browser has.
    pub recorded: bool,
}

/// The permissions a collector depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionReport {
    /// The one required permission on macOS (architecture §5).
    pub accessibility: Permission,
    /// The optional permission for each browser the collector can ask. Empty
    /// for a collector that asks none.
    pub automation: Vec<BrowserAutomation>,
    /// The installed browsers whose private windows cannot be detected, which
    /// a person can opt in to record. Empty for a collector that has none.
    pub private_unknown: Vec<PrivateUnknownBrowser>,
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
