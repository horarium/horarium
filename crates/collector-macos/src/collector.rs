//! [`MacCollector`]: the system calls behind the [`sampler`](crate::sampler).

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::time::Duration;

use block2::RcBlock;
use horarium_collector_api::{
    AppRef, Collector, CollectorError, MonotonicInstant, Permission, PermissionReport, SnapshotSink,
};
use horarium_model::{Timestamp, UtcInstant, Zone};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceDidActivateApplicationNotification, NSWorkspaceDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement};
use objc2_core_foundation::{
    CFDictionary, CFNotificationCenter, CFNotificationName, CFNotificationSuspensionBehavior,
    CFRetained, CFString,
};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
use objc2_foundation::{NSNotification, NSNotificationName, NSTimeZone};

use crate::ax;
use crate::sampler::{
    Accessibility, AxFailure, FrontApp, Sampler, SamplingLoop, System, Timing, Waker,
};
use crate::session::SessionEvent;

/// The collector for macOS (`docs/architecture.md` §5).
///
/// It follows application switches, sleep and user switches through
/// `NSWorkspace`, and the screen lock through the distributed notification
/// center. Both deliver only while the main run loop runs: the program that subscribes must
/// run it, as every application with a user interface does. The sink is called
/// on a thread of the collector. Dropping the collector stops it and waits for
/// the sample in progress and the closing gap, which can take over a second.
#[derive(Default)]
pub struct MacCollector {
    running: Option<SamplingLoop>,
}

impl MacCollector {
    /// A collector that has not started.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Collector for MacCollector {
    /// Starts also without Accessibility: window titles and documents are
    /// missing until it is granted, which takes effect without a restart.
    fn subscribe(&mut self, sink: SnapshotSink) -> Result<(), CollectorError> {
        if self.running.is_some() {
            return Err(CollectorError::Unavailable("already subscribed".into()));
        }
        ax::set_timeout();
        let unavailable = |error: std::io::Error| CollectorError::Unavailable(error.to_string());
        let sampler = Sampler::new(MacSystem::default(), MacAccessibility, Timing::default())
            .map_err(unavailable)?;
        let running = SamplingLoop::spawn(sampler, sink).map_err(unavailable)?;
        observe_workspace(&running.waker());
        observe_screen_lock(running.waker())?;
        self.running = Some(running);
        Ok(())
    }

    fn permissions(&self) -> PermissionReport {
        // SAFETY: the call has no preconditions.
        let trusted = unsafe { AXIsProcessTrusted() };
        PermissionReport {
            accessibility: if trusted {
                Permission::Granted
            } else {
                Permission::Denied
            },
        }
    }
}

/// Wakes the sampling loop when another application comes to the front, and
/// reports sleep, wake and user switches to it. The observers are never
/// removed, which keeps the collector free of Objective-C objects tied to one
/// thread; after the loop has stopped they do nothing.
fn observe_workspace(waker: &Waker) {
    let activated = waker.clone();
    // SAFETY: the names are constants of AppKit.
    let (activation, sessions) = unsafe {
        (
            NSWorkspaceDidActivateApplicationNotification,
            [
                (NSWorkspaceWillSleepNotification, SessionEvent::WillSleep),
                (NSWorkspaceDidWakeNotification, SessionEvent::DidWake),
                (
                    NSWorkspaceSessionDidResignActiveNotification,
                    SessionEvent::Resigned,
                ),
                (
                    NSWorkspaceSessionDidBecomeActiveNotification,
                    SessionEvent::BecameActive,
                ),
            ],
        )
    };
    observe(activation, move || activated.wake());
    for (name, event) in sessions {
        let waker = waker.clone();
        observe(name, move || waker.report(event));
    }
}

fn observe(name: &NSNotificationName, notified: impl Fn() + 'static) {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| notified());
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: without a queue the block runs on the posting thread, and what
    // the callers capture may be used from any thread.
    let _observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
    };
}

/// The screen lock has no public notification; these two distributed ones are
/// what macOS posts. They are asked for at once: by default the system holds
/// them back from an application that is not active.
fn observe_screen_lock(waker: Waker) -> Result<(), CollectorError> {
    let center = CFNotificationCenter::distributed_center()
        .ok_or_else(|| CollectorError::Unavailable("no distributed notification center".into()))?;
    // Never freed, as the observers are never removed.
    let waker: *const Waker = Box::leak(Box::new(waker));
    for (name, callback) in [
        ("com.apple.screenIsLocked", screen_locked as Callback),
        ("com.apple.screenIsUnlocked", screen_unlocked as Callback),
    ] {
        // SAFETY: the observer is a `Waker` that lives as long as the process,
        // which is what both callbacks expect; a distributed notification may
        // be observed without an object.
        unsafe {
            center.add_observer(
                waker.cast::<c_void>(),
                Some(callback),
                Some(&CFString::from_static_str(name)),
                ptr::null(),
                CFNotificationSuspensionBehavior::DeliverImmediately,
            );
        }
    }
    Ok(())
}

type Callback = unsafe extern "C-unwind" fn(
    *mut CFNotificationCenter,
    *mut c_void,
    *const CFNotificationName,
    *const c_void,
    *const CFDictionary,
);

unsafe extern "C-unwind" fn screen_locked(
    _: *mut CFNotificationCenter,
    observer: *mut c_void,
    _: *const CFNotificationName,
    _: *const c_void,
    _: *const CFDictionary,
) {
    // SAFETY: `observer` is the leaked `Waker` given to `add_observer`.
    let waker = unsafe { &*observer.cast::<Waker>() };
    waker.report(SessionEvent::ScreenLocked);
}

unsafe extern "C-unwind" fn screen_unlocked(
    _: *mut CFNotificationCenter,
    observer: *mut c_void,
    _: *const CFNotificationName,
    _: *const c_void,
    _: *const CFDictionary,
) {
    // SAFETY: `observer` is the leaked `Waker` given to `add_observer`.
    let waker = unsafe { &*observer.cast::<Waker>() };
    waker.report(SessionEvent::ScreenUnlocked);
}

/// Keeps the zone of the last sample, so that the database is searched only
/// when the zone changes.
#[derive(Default)]
struct MacSystem {
    zone: Option<(String, Zone)>,
}

impl MacSystem {
    fn zone(&mut self) -> Zone {
        // The process keeps the zone it first saw until told otherwise.
        NSTimeZone::resetSystemTimeZone();
        let system = NSTimeZone::systemTimeZone();
        let name = system.name().to_string();
        if let Some((_, zone)) = self.zone.as_ref().filter(|(last, _)| *last == name) {
            return zone.clone();
        }
        match Zone::iana(&name) {
            Ok(zone) => {
                self.zone = Some((name, zone.clone()));
                zone
            }
            // A zone the bundled database lacks: its offset right now.
            Err(_) => i32::try_from(system.secondsFromGMT())
                .ok()
                .and_then(|seconds| Zone::fixed(seconds).ok())
                .unwrap_or_else(|| Zone::fixed(0).expect("zero is in range")),
        }
    }
}

impl System for MacSystem {
    fn frontmost(&mut self) -> Option<FrontApp> {
        autoreleasepool(|_| {
            let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
            Some(FrontApp {
                pid: app.processIdentifier(),
                app: AppRef {
                    bundle_id: app.bundleIdentifier().map_or_default(|id| id.to_string()),
                    name: app.localizedName().map_or_default(|name| name.to_string()),
                },
            })
        })
    }

    fn idle_for(&mut self) -> Duration {
        // `u32::MAX` is `kCGAnyInputEventType`.
        let seconds = CGEventSource::seconds_since_last_event_type(
            CGEventSourceStateID::CombinedSessionState,
            CGEventType(u32::MAX),
        );
        Duration::try_from_secs_f64(seconds).unwrap_or_default()
    }

    fn now(&mut self) -> (Timestamp, MonotonicInstant) {
        let zone = autoreleasepool(|_| self.zone());
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // `CLOCK_MONOTONIC_RAW` keeps running during sleep, unlike the clock
        // behind `std::time::Instant`.
        // SAFETY: `time` is a valid place for the result.
        let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC_RAW, &raw mut time) };
        assert_eq!(status, 0, "the monotonic clock cannot be read");
        let since_origin = Duration::new(
            u64::try_from(time.tv_sec).unwrap_or_default(),
            u32::try_from(time.tv_nsec).unwrap_or_default(),
        );
        (
            Timestamp::new(UtcInstant::now(), zone),
            MonotonicInstant::new(since_origin),
        )
    }
}

struct MacAccessibility;

/// An attribute the application does not have is no value, not a failure.
fn read(
    element: &AXUIElement,
    name: &'static str,
) -> Result<Option<CFRetained<objc2_core_foundation::CFType>>, AxFailure> {
    match ax::attribute(element, name) {
        Ok(value) => Ok(Some(value)),
        Err(AXError::NoValue | AXError::AttributeUnsupported) => Ok(None),
        Err(AXError::CannotComplete) => Err(AxFailure::CannotComplete),
        Err(_) => Err(AxFailure::Other),
    }
}

fn read_string(element: &AXUIElement, name: &'static str) -> Result<Option<String>, AxFailure> {
    Ok(read(element, name)?
        .and_then(|value| value.downcast::<CFString>().ok())
        .map(|string| string.to_string()))
}

impl Accessibility for MacAccessibility {
    type Window = CFRetained<AXUIElement>;

    fn focused_window(&mut self, pid: i32) -> Result<Option<Self::Window>, AxFailure> {
        // SAFETY: any process identifier is accepted; a stale one makes the
        // requests fail with an error.
        let element = unsafe { AXUIElement::new_application(pid) };
        Ok(read(&element, "AXFocusedWindow")?
            .and_then(|value| value.downcast::<AXUIElement>().ok()))
    }

    fn title(&mut self, window: &Self::Window) -> Result<Option<String>, AxFailure> {
        read_string(window, "AXTitle")
    }

    fn document(&mut self, window: &Self::Window) -> Result<Option<String>, AxFailure> {
        read_string(window, "AXDocument")
    }
}
