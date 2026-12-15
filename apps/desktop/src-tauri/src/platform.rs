//! The collector of the system the app runs on.

#[cfg(target_os = "macos")]
pub use horarium_collector_macos::MacCollector as PlatformCollector;

/// The collector, ready to subscribe. On macOS this also shows the system
/// dialog that asks for Accessibility, if it is not granted yet.
#[cfg(target_os = "macos")]
pub fn collector() -> PlatformCollector {
    // The menu says when it is missing; recording starts either way.
    let _ = horarium_collector_macos::request_accessibility();
    // A browser window whose private state is unknown is withheld (ADR-0014).
    PlatformCollector::new(horarium_collector_macos::UnknownPrivate::default())
}

#[cfg(not(target_os = "macos"))]
pub use other::PlatformCollector;

#[cfg(not(target_os = "macos"))]
pub fn collector() -> PlatformCollector {
    PlatformCollector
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
            }
        }
    }
}
