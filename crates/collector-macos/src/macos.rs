//! The calls of the probe into macOS. Everything here runs on the main thread, which both
//! `NSWorkspace` updates and `NSAppleScript` require.

use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::ptr::{self, NonNull};
use std::time::{Duration, Instant};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, msg_send};
use objc2_app_kit::NSWorkspace;
use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFArray, CFRetained, CFString, CFType, CFURL};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
use objc2_foundation::{NSAppleEventDescriptor, NSAppleScript, NSDictionary, NSString};

use crate::ax::{self, attribute, request_accessibility};
use crate::run_loop::wait_until;
use crate::{Browser, Options, Record, RunError, browser, document_path, text, web_url};

/// The collector polls once per second (§5).
const INTERVAL: Duration = Duration::from_secs(1);
/// Bounds of the search for a Firefox page in the Accessibility tree.
const MAX_ELEMENTS: usize = 2000;
const MAX_CHILDREN: isize = 200;
/// A browser that stops answering must not stall the output.
const SEARCH_TIME: Duration = Duration::from_millis(500);

/// Prints one JSON line per second to standard output until the duration in
/// `options` has passed, or for ever. A sample that takes longer than
/// [`INTERVAL`] (a browser slow to answer can hold one for about two seconds)
/// is followed by the next one at once, without catching up.
///
/// # Errors
///
/// A record cannot be serialised, or standard output cannot be written. A
/// closed pipe ends the run successfully.
pub fn run(options: &Options) -> Result<(), RunError> {
    if !request_accessibility() {
        eprintln!(
            "Accessibility is not granted: window titles, documents and Firefox addresses \
             will be missing. Grant it in System Settings > Privacy & Security > \
             Accessibility; it takes effect on the next sample, without a restart."
        );
    }
    ax::set_timeout();

    let mut scripts = Scripts::default();
    let mut output = io::stdout().lock();
    let started = Instant::now();
    let mut next = started;
    while options
        .duration
        .is_none_or(|duration| started.elapsed() < duration)
    {
        let record = autoreleasepool(|_| observe(&mut scripts));
        let line = serde_json::to_string(&record).map_err(RunError::Serialise)?;
        match writeln!(output, "{line}").and_then(|()| output.flush()) {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            result => result.map_err(RunError::Write)?,
        }
        next = (next + INTERVAL).max(Instant::now());
        wait_until(next);
    }
    Ok(())
}

fn observe(scripts: &mut Scripts) -> Record {
    let mut record = Record {
        // `u32::MAX` is `kCGAnyInputEventType`.
        idle_seconds: CGEventSource::seconds_since_last_event_type(
            CGEventSourceStateID::CombinedSessionState,
            CGEventType(u32::MAX),
        ),
        ..Record::default()
    };
    let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
        record.errors.push("no frontmost application".into());
        return record;
    };
    let bundle_id = app.bundleIdentifier().map(|id| id.to_string());
    record.bundle_id = bundle_id.as_deref().and_then(text);
    record.app_name = app.localizedName().and_then(|name| text(&name.to_string()));

    // SAFETY: any process identifier is accepted; a stale one makes the
    // requests below fail with an error.
    let element = unsafe { AXUIElement::new_application(app.processIdentifier()) };
    let window = match attribute(&element, "AXFocusedWindow") {
        Ok(value) => value.downcast::<AXUIElement>().ok(),
        // An application without a window is not an error.
        Err(AXError::NoValue | AXError::AttributeUnsupported) => None,
        Err(error) => {
            record.errors.push(ax_error("AXFocusedWindow", error));
            None
        }
    };
    if let Some(window) = &window {
        record.window_title =
            string_attribute(window, "AXTitle", &mut record.errors).and_then(|t| text(&t));
        record.document_path = string_attribute(window, "AXDocument", &mut record.errors)
            .and_then(|d| document_path(&d));
    }

    match bundle_id.as_deref().and_then(browser) {
        // Without a window there is no page to look for, and the window
        // error, if any, is already recorded.
        Some((Browser::Firefox, _)) => match window.map(page_address) {
            Some(Ok(address)) => record.url = web_url(&address),
            Some(Err(error)) => record.errors.push(error.into()),
            None => {}
        },
        Some((kind, id)) => match scripts.address(kind, id) {
            Ok(address) => record.url = address.as_deref().and_then(web_url),
            Err(error) => record.errors.push(error),
        },
        None => {}
    }
    record
}

/// A string attribute. An application that simply does not have it is not an
/// error worth reporting.
fn string_attribute(
    element: &AXUIElement,
    name: &'static str,
    errors: &mut Vec<String>,
) -> Option<String> {
    match attribute(element, name) {
        Ok(value) => value.downcast::<CFString>().ok().map(|s| s.to_string()),
        Err(AXError::NoValue | AXError::AttributeUnsupported) => None,
        Err(error) => {
            errors.push(ax_error(name, error));
            None
        }
    }
}

fn ax_error(name: &str, error: AXError) -> String {
    format!("{name}: AXError {}", error.0)
}

/// The address of the first web area below `window`, searched breadth first so
/// that the page itself is found before the frames inside it. The error tells
/// "no web area found" from "a web area without an address".
fn page_address(window: CFRetained<AXUIElement>) -> Result<String, &'static str> {
    const NOT_FOUND: &str = "no page address in the Accessibility tree";
    const NO_URL: &str = "a web area without an address in the Accessibility tree";
    let deadline = Instant::now() + SEARCH_TIME;
    let mut queue = VecDeque::from([window]);
    let mut web_area_without_url = false;
    for _ in 0..MAX_ELEMENTS {
        if Instant::now() >= deadline {
            break;
        }
        let Some(element) = queue.pop_front() else {
            break;
        };
        let is_web_area = attribute(&element, "AXRole")
            .ok()
            .and_then(|role| role.downcast::<CFString>().ok())
            .is_some_and(|role| role.to_string() == "AXWebArea");
        if is_web_area {
            // Never descends into the page: the web areas inside it are
            // frames, whose address is not the page's. A web area without an
            // address (a new tab, a sidebar still loading) is skipped.
            if let Ok(url) = attribute(&element, "AXURL")
                && let Ok(url) = url.downcast::<CFURL>()
            {
                return Ok(url.string().to_string());
            }
            web_area_without_url = true;
            continue;
        }
        queue.extend(children(&element));
    }
    Err(if web_area_without_url {
        NO_URL
    } else {
        NOT_FOUND
    })
}

fn children(element: &AXUIElement) -> Vec<CFRetained<AXUIElement>> {
    let mut values: *const CFArray = ptr::null();
    // SAFETY: `values` is a valid place for the result.
    let error = unsafe {
        element.copy_attribute_values(
            &CFString::from_static_str("AXChildren"),
            0,
            MAX_CHILDREN,
            NonNull::from(&mut values),
        )
    };
    let Some(values) = NonNull::new(values.cast_mut()) else {
        return Vec::new();
    };
    // SAFETY: the function hands over one reference to the array.
    let values = unsafe { CFRetained::from_raw(values) };
    if error != AXError::Success {
        return Vec::new();
    }
    // SAFETY: every member of a CoreFoundation array is a CoreFoundation
    // object; the type of each is checked by the downcast below.
    let values = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(values) };
    values
        .iter()
        .filter_map(|value| value.downcast::<AXUIElement>().ok())
        .collect()
}

/// Apple Events scripts, compiled once for each browser.
#[derive(Default)]
struct Scripts(HashMap<&'static str, Retained<NSAppleScript>>);

impl Scripts {
    /// The address of the active tab of the front window, `None` when the
    /// browser has no window.
    fn address(&mut self, kind: Browser, id: &'static str) -> Result<Option<String>, String> {
        let script = match self.0.entry(id) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let tab = match kind {
                    Browser::Safari => "current tab",
                    _ => "active tab",
                };
                // `id` comes from the fixed list in `browser`.
                let source = format!(
                    "with timeout of 1 seconds\n\
                     tell application id \"{id}\"\n\
                     if (count of windows) is 0 then return \"\"\n\
                     return URL of {tab} of front window\n\
                     end tell\n\
                     end timeout"
                );
                let script = NSAppleScript::initWithSource(
                    NSAppleScript::alloc(),
                    &NSString::from_str(&source),
                )
                .ok_or("Apple Events: cannot create the script")?;
                entry.insert(script)
            }
        };
        let mut error: Option<Retained<NSDictionary>> = None;
        // The generated binding declares a result that is never nil and would
        // panic when the script fails, so the message is sent by hand.
        // SAFETY: `executeAndReturnError:` takes a pointer to a dictionary
        // pointer and returns a descriptor or nil.
        let result: Option<Retained<NSAppleEventDescriptor>> =
            unsafe { msg_send![&**script, executeAndReturnError: &mut error] };
        match result {
            Some(result) => Ok(result.stringValue().map(|url| url.to_string())),
            None => Err(format!(
                "Apple Events: error {}",
                error
                    .and_then(|error| error_number(&error))
                    .unwrap_or_else(|| "unknown".into())
            )),
        }
    }
}

/// `NSAppleScriptErrorNumber`, such as -1743 when Automation is denied.
fn error_number(error: &NSDictionary) -> Option<String> {
    let key = NSString::from_str("NSAppleScriptErrorNumber");
    // SAFETY: `objectForKey:` accepts any object as a key and returns an
    // object or nil.
    let number: Option<Retained<AnyObject>> = unsafe { msg_send![error, objectForKey: &*key] };
    number.map(|number| {
        // SAFETY: every object answers `description` with a string.
        let description: Retained<NSString> = unsafe { msg_send![&*number, description] };
        description.to_string()
    })
}
