use std::path::PathBuf;
use std::time::Duration;

use horarium_model::Timestamp;
use url::Url;

/// A reading of a monotonic clock: the time since an origin that is fixed for
/// one stream. Only differences between readings of the same stream mean
/// anything.
///
/// A collector uses a clock that keeps running during sleep where the system
/// has one. Consumers must not rely on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MonotonicInstant(Duration);

impl MonotonicInstant {
    /// The reading `since_origin` after the origin of the clock.
    #[must_use]
    pub fn new(since_origin: Duration) -> Self {
        Self(since_origin)
    }

    /// The time from `earlier` to this reading, or `None` if `earlier` is in
    /// fact later.
    #[must_use]
    pub fn checked_duration_since(self, earlier: Self) -> Option<Duration> {
        self.0.checked_sub(earlier.0)
    }

    /// The reading `duration` after this one, or `None` on overflow.
    #[must_use]
    pub fn checked_add(self, duration: Duration) -> Option<Self> {
        self.0.checked_add(duration).map(Self)
    }
}

/// The application in front.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AppRef {
    /// The bundle identifier, such as `com.example.editor`.
    pub bundle_id: String,
    /// The name shown to people.
    pub name: String,
}

/// What a collector can tell about the session. There is no idle state here:
/// the [`Coalescer`](crate::Coalescer) derives it from [`Snapshot::idle_for`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReportedState {
    /// The session is in use, or at least not locked or asleep.
    Active,
    /// The screen is locked, or another user's session is in front.
    Locked,
    /// The computer is asleep.
    Asleep,
}

/// Whether somebody was at the computer, as recorded in a
/// [`RawSpan`](crate::RawSpan).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PresenceState {
    /// In use.
    Active,
    /// No input for the idle threshold and no other sign of presence. Only the
    /// coalescer produces it.
    Idle,
    /// The screen is locked, or another user's session is in front.
    Locked,
    /// The computer is asleep.
    Asleep,
}

/// Signs of presence other than input. Time with any of them is not idle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Signals {
    /// A call or meeting is in progress.
    pub call: bool,
    /// A video is playing full screen.
    pub fullscreen_video: bool,
}

impl Signals {
    /// Whether any sign of presence is on.
    #[must_use]
    pub fn presence(self) -> bool {
        self.call || self.fullscreen_video
    }
}

/// One observation of the system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// System time and time zone.
    pub at: Timestamp,
    /// Monotonic time, for durations.
    pub mono: MonotonicInstant,
    /// Time since the last input from a person.
    pub idle_for: Duration,
    /// The application in front. A collector that does not look at the screen
    /// while `state` is not [`ReportedState::Active`] sends both fields empty
    /// and no window text; the macOS collector does so.
    pub app: AppRef,
    /// The title of the focused window.
    pub window_title: Option<String>,
    /// The path of the document in the window.
    pub document: Option<PathBuf>,
    /// The page address as the collector read it. The
    /// [`PrivacyFilter`](crate::PrivacyFilter) removes what must not be stored.
    pub url: Option<Url>,
    /// The value an extraction method read from the window, for an
    /// application whose profile names one and that the person turned it on
    /// for ([ADR-0019](../../../docs/adr/0019-ax-field-method.md)). Untrusted
    /// text like the title.
    pub method_field: Option<String>,
    /// What the session is doing. Idleness is decided from `idle_for`.
    pub state: ReportedState,
    /// Signs of presence other than input.
    pub signals: Signals,
    /// The window in front is a private browsing window. Such a snapshot is
    /// never recorded.
    pub private: bool,
}

/// What a collector sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    /// An observation.
    Snapshot(Box<Snapshot>),
    /// Nothing is recorded from this moment until the next snapshot: a private
    /// window, an excluded application, a pause, or the collector stopping.
    Gap {
        /// System time and time zone.
        at: Timestamp,
        /// Monotonic time.
        mono: MonotonicInstant,
        /// Time since the last input from a person, as in
        /// [`Snapshot::idle_for`]. It tells input made since the previous
        /// snapshot, such as the click that opened a private window.
        idle_for: Duration,
    },
}

impl From<Snapshot> for Input {
    fn from(snapshot: Snapshot) -> Self {
        Self::Snapshot(Box::new(snapshot))
    }
}
