//! [`MacCollector`]: the system calls behind the [`sampler`](crate::sampler).

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr::{self, NonNull};
use std::time::Duration;

use block2::RcBlock;
use horarium_collector_api::{
    AppRef, BrowserAutomation, Collector, CollectorError, Moment, MonotonicInstant, Permission,
    PermissionReport, SnapshotSink,
};
use horarium_model::{Timestamp, UtcInstant, Zone};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2::runtime::{AnyObject, NSObjectProtocol};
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

use crate::ax_field::{self, Element, FieldSpec, Found, Frame, Limits, Tree};
use crate::record::{private_unknown_browsers, reported_automation};
use crate::sampler::{
    Accessibility, AxFailure, FrontApp, PolicyHandle, Sampler, SamplingLoop, System, Timing,
    UnknownPrivate, UnknownPrivatePolicy, Waker,
};
use crate::session::SessionEvent;
use crate::{AeFailure, AppleEvents, apple_events, ax};

/// The collector for macOS (`docs/architecture.md` §5).
///
/// It follows application switches, sleep and user switches through
/// `NSWorkspace`, and the screen lock through the distributed notification
/// center. Both deliver only while the main run loop runs: the program that
/// subscribes must run it, as every application with a user interface does.
/// The sink is called on a thread of the collector. Dropping the collector
/// stops it and waits for the sample in progress and the closing gap, which
/// can take over a second. It also removes its observers from the workspace
/// notification center, so a collector can be dropped and created again
/// without leaving those registrations behind. The two screen-lock observers
/// of the distributed center stay registered for the life of the process.
#[derive(Default)]
pub struct MacCollector {
    unknown_private: PolicyHandle,
    ax_fields: HashMap<String, FieldSpec>,
    // Declared before `running`, so that the observers are gone before the
    // loop is stopped. `Drop` does not depend on the order, but it costs
    // nothing.
    observers: Option<WorkspaceObservers>,
    running: Option<SamplingLoop>,
}

impl MacCollector {
    /// A collector that has not started. `unknown_private` says what to record
    /// of a browser window that may be private without the browser saying so:
    /// an `UnknownPrivate` for every browser, or an `UnknownPrivatePolicy` for
    /// each. The default is to withhold it (ADR-0014, ADR-0021).
    #[must_use]
    pub fn new(unknown_private: impl Into<UnknownPrivatePolicy>) -> Self {
        Self {
            unknown_private: PolicyHandle::new(unknown_private),
            ax_fields: HashMap::new(),
            observers: None,
            running: None,
        }
    }

    /// The handle that changes what is recorded of a browser window whose
    /// private state is unknown, while the collector runs: a change applies
    /// from the next sample (ADR-0021).
    #[must_use]
    pub fn policy_handle(&self) -> PolicyHandle {
        self.unknown_private.clone()
    }

    /// Turns the `ax_field` method on for the applications in `fields`, by
    /// bundle identifier (ADR-0019). Without it no application is searched.
    #[must_use]
    pub fn with_ax_fields(mut self, fields: HashMap<String, FieldSpec>) -> Self {
        self.ax_fields = fields;
        self
    }
}

impl Collector for MacCollector {
    /// Starts also without Accessibility: window titles and documents are
    /// missing until it is granted, which takes effect without a restart.
    /// The system asks for Automation when a browser is first read.
    fn subscribe(&mut self, sink: SnapshotSink) -> Result<(), CollectorError> {
        if self.running.is_some() {
            return Err(CollectorError::Unavailable("already subscribed".into()));
        }
        ax::set_timeout();
        let unavailable = |error: std::io::Error| CollectorError::Unavailable(error.to_string());
        let sampler = Sampler::new(MacSystem::default(), MacAccessibility, Timing::default())
            .map_err(unavailable)?
            .with_policy_handle(self.unknown_private.clone())
            .with_ax_fields(self.ax_fields.clone());
        let running = SamplingLoop::spawn(sampler, sink).map_err(unavailable)?;
        // The screen-lock observers first: if they fail, nothing is left
        // registered.
        observe_screen_lock(running.waker())?;
        self.observers = Some(observe_workspace(&running.waker()));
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
            // Safari is included only when this policy can send it an event.
            automation: reported_automation(|bundle_id| {
                self.unknown_private.for_browser(bundle_id) == UnknownPrivate::Record
            })
            .map(|bundle_id| BrowserAutomation {
                bundle_id: bundle_id.into(),
                state: apple_events::automation(bundle_id),
            })
            .collect(),
            private_unknown: private_unknown_browsers(
                apple_events::installed,
                apple_events::automation,
                |bundle_id| self.unknown_private.for_browser(bundle_id) == UnknownPrivate::Record,
            ),
        }
    }

    fn moment(&self) -> Option<Moment> {
        let mut system = MacSystem::default();
        let (at, mono) = system.now();
        Some(Moment {
            at,
            mono,
            idle_for: system.idle_for(),
        })
    }
}

/// The registrations of the blocks that wake the sampling loop and report
/// sleep, wake and user switches to it. Removes them from the workspace
/// notification center when dropped.
struct WorkspaceObservers(Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>);

// SAFETY: `Drop` runs on whichever thread drops the collector, and it does
// three things there:
// - It looks up `NSWorkspace::sharedWorkspace()` and its notification center.
//   The bindings do not mark either as main-thread-only, and `start` already
//   makes the same calls on the caller's thread.
// - It hands each token back to `removeObserver:`. `NSNotificationCenter` is
//   documented as safe to use from any thread.
// - It releases the tokens. Objective-C reference counting is atomic, and a
//   token has no thread affinity: it is only an opaque handle of the center.
//   If this is the last reference, the token frees its block, which captures
//   only a `Waker` and possibly a `SessionEvent` (a plain `Copy` enum), and
//   both may be dropped on any thread.
// The tokens are not read or retained anywhere else.
unsafe impl Send for WorkspaceObservers {}

impl Drop for WorkspaceObservers {
    fn drop(&mut self) {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        for token in &self.0 {
            // SAFETY: each token came from `addObserverForName:...` on this
            // center.
            unsafe { center.removeObserver(AsRef::<AnyObject>::as_ref(&**token)) };
        }
    }
}

/// Wakes the sampling loop when another application comes to the front, and
/// reports sleep, wake and user switches to it. The returned guard removes the
/// observers; after the loop has stopped a block still in flight does nothing.
fn observe_workspace(waker: &Waker) -> WorkspaceObservers {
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
    let mut tokens = Vec::with_capacity(1 + sessions.len());
    tokens.push(observe(activation, move || activated.wake()));
    for (name, event) in sessions {
        let waker = waker.clone();
        tokens.push(observe(name, move || waker.report(event)));
    }
    WorkspaceObservers(tokens)
}

fn observe(
    name: &NSNotificationName,
    notified: impl Fn() + 'static,
) -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| notified());
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: without a queue the block runs on the posting thread, and what
    // the callers capture may be used from any thread.
    unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) }
}

/// The screen lock has no public notification; these two distributed ones are
/// what macOS posts. They are asked for at once: by default the system holds
/// them back from an application that is not active.
fn observe_screen_lock(waker: Waker) -> Result<(), CollectorError> {
    let center = CFNotificationCenter::distributed_center()
        .ok_or_else(|| CollectorError::Unavailable("no distributed notification center".into()))?;
    // Never freed: unlike the workspace observers, these two are never
    // removed (issue #90).
    let waker: *const Waker = Box::leak(Box::new(waker));
    for (name, callback) in [
        ("com.apple.screenIsLocked", screen_locked as Callback),
        ("com.apple.screenIsUnlocked", screen_unlocked as Callback),
    ] {
        // Never released either: the center is not documented to retain the
        // name, so it must outlive the registration, which lasts as long as
        // the process.
        let name = ManuallyDrop::new(CFString::from_static_str(name));
        // SAFETY: the observer is a `Waker` that lives as long as the process,
        // which is what both callbacks expect; the name is never released; a
        // distributed notification may be observed without an object.
        unsafe {
            center.add_observer(
                waker.cast::<c_void>(),
                Some(callback),
                Some(&name),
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
                launched: app.launchDate().and_then(|date| {
                    Duration::try_from_secs_f64(date.timeIntervalSince1970()).ok()
                }),
                app: AppRef {
                    bundle_id: app.bundleIdentifier().map_or_default(|id| id.to_string()),
                    name: app.localizedName().map_or_default(|name| name.to_string()),
                },
            })
        })
    }

    fn own_pid(&mut self) -> Option<i32> {
        i32::try_from(std::process::id()).ok()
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

    fn field(&mut self, window: &Self::Window, title: &str, spec: FieldSpec) -> Found {
        ax_field::find(&mut AxTree, window.clone(), title, spec, Limits::default())
    }

    fn enable_web_content(&mut self, pid: i32) {
        ax::enable_web_content(pid);
    }
}

/// The Accessibility tree of an application, for the `ax_field` search.
struct AxTree;

impl Tree for AxTree {
    type Node = CFRetained<AXUIElement>;

    fn children(&mut self, node: &Self::Node) -> Vec<Self::Node> {
        ax::children(node)
    }

    fn element(&mut self, node: &Self::Node) -> Element {
        let (role, frame) = ax::role_and_frame(node);
        Element {
            role,
            frame: frame.map(|rect| Frame {
                x: rect.origin.x,
                y: rect.origin.y,
                width: rect.size.width,
                height: rect.size.height,
            }),
        }
    }

    fn value(&mut self, node: &Self::Node) -> Option<String> {
        read_string(node, "AXValue").ok().flatten()
    }
}

impl AppleEvents for MacAccessibility {
    fn window_mode(&mut self, pid: i32) -> Result<String, AeFailure> {
        apple_events::window_mode(pid)
    }

    fn tab_url(&mut self, pid: i32, safari: bool) -> Result<String, AeFailure> {
        apple_events::tab_url(pid, safari)
    }

    fn window_name(&mut self, pid: i32) -> Result<String, AeFailure> {
        apple_events::window_name(pid)
    }
}
