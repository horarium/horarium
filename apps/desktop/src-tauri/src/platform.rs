//! The collector of the system the app runs on.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use horarium_commands::BrowserOptIn;
use horarium_model::{UtcInstant, Zone};

#[cfg(target_os = "macos")]
pub use horarium_collector_macos::MacCollector as PlatformCollector;

/// The browsers recorded although their private windows cannot be detected,
/// as the running collector has them, and the handle that changes them while
/// recording. This is the source of truth for the window: the file is read
/// once, when the app starts, so an edit of it while the app runs is not
/// applied by a later change (ADR-0021).
#[derive(Clone)]
pub struct BrowserPolicy {
    live: Arc<Mutex<BrowserOptIn>>,
    /// Held for the whole of a change, which reads the live set, does file
    /// I/O and applies the result: two changes must not interleave.
    change: Arc<Mutex<()>>,
    #[cfg(target_os = "macos")]
    handle: horarium_collector_macos::PolicyHandle,
}

impl BrowserPolicy {
    /// Waits for any change in progress and keeps others out while the guard
    /// lives.
    pub fn begin_change(&self) -> MutexGuard<'_, ()> {
        self.change.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The opt-in the running collector uses.
    pub fn current(&self) -> BrowserOptIn {
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Makes `opt_in` the running collector's from the next sample on.
    pub fn apply(&self, opt_in: &BrowserOptIn) {
        #[cfg(target_os = "macos")]
        self.handle
            .set(horarium_collector_macos::UnknownPrivatePolicy::record_for(
                opt_in.bundle_ids(),
            ));
        *self.live.lock().unwrap_or_else(PoisonError::into_inner) = opt_in.clone();
    }
}

/// The system's zone at `now`; a fixed offset if the zone has no name that
/// the bundled database knows.
///
/// # Panics
///
/// If the system's offset is outside the supported range.
pub fn system_zone(now: UtcInstant) -> Zone {
    let system = jiff::tz::TimeZone::system();
    system
        .iana_name()
        .and_then(|name| Zone::iana(name).ok())
        .or_else(|| Zone::fixed(system.to_offset(now).seconds()).ok())
        .expect("a system offset is within the supported range")
}

/// Shows the system dialog that asks for Accessibility, if it is not granted
/// yet. Only the instance that records calls it: one that is refused the
/// database (another is running) has no use for the permission.
#[cfg(target_os = "macos")]
pub fn request_accessibility() {
    // The menu says when it is missing; recording starts either way.
    let _ = horarium_collector_macos::request_accessibility();
}

/// Nothing to ask for elsewhere.
#[cfg(not(target_os = "macos"))]
pub fn request_accessibility() {}

/// The collector, ready to subscribe, with the extraction methods the person
/// turned on, and the handle that changes what it records of browsers. It asks
/// for nothing and has no effect outside the returned values (it is built
/// before the database is opened, by every instance); the permission prompt is
/// [`request_accessibility`], which the instance that records calls.
///
/// A browser window whose private state is unknown is withheld, unless the
/// person opted that browser in (ADR-0014, ADR-0021).
#[cfg(target_os = "macos")]
pub fn collector(
    opt_in: &BrowserOptIn,
    methods: &[horarium_commands::EnabledMethod],
) -> (PlatformCollector, BrowserPolicy) {
    use horarium_collector_api::Method;
    use horarium_collector_macos::ax_field::FieldSpec;

    let fields = methods
        .iter()
        .map(|enabled| match &enabled.method {
            Method::AxField {
                ancestor_levels,
                band,
                max_gap,
                ..
            } => (
                enabled.bundle_id.clone(),
                FieldSpec {
                    ancestor_levels: *ancestor_levels,
                    band: *band,
                    max_gap: *max_gap,
                },
            ),
        })
        .collect();
    let collector = PlatformCollector::new(
        horarium_collector_macos::UnknownPrivatePolicy::record_for(opt_in.bundle_ids()),
    )
    .with_ax_fields(fields);
    let handle = collector.policy_handle();
    (
        collector,
        BrowserPolicy {
            live: Arc::new(Mutex::new(opt_in.clone())),
            change: Arc::default(),
            handle,
        },
    )
}

#[cfg(not(target_os = "macos"))]
pub use other::PlatformCollector;

#[cfg(not(target_os = "macos"))]
pub fn collector(
    opt_in: &BrowserOptIn,
    _: &[horarium_commands::EnabledMethod],
) -> (PlatformCollector, BrowserPolicy) {
    (
        PlatformCollector,
        BrowserPolicy {
            live: Arc::new(Mutex::new(opt_in.clone())),
            change: Arc::default(),
        },
    )
}

/// Elsewhere there is nothing to collect with; the app builds only so that its
/// tests run.
#[cfg(not(target_os = "macos"))]
mod other {
    use horarium_collector_api::{
        Collector, CollectorError, Permission, PermissionReport, SnapshotSink,
    };

    pub struct PlatformCollector;

    impl Collector for PlatformCollector {
        fn subscribe(&mut self, _: SnapshotSink) -> Result<(), CollectorError> {
            Err(CollectorError::Unavailable(
                "only macOS is supported".into(),
            ))
        }

        fn permissions(&self) -> PermissionReport {
            PermissionReport {
                accessibility: Permission::NotRequired,
                automation: Vec::new(),
                private_unknown: Vec::new(),
            }
        }
    }
}
