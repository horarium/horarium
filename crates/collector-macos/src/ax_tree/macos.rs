//! The Accessibility walk of the `ax_tree` example, on macOS.

use std::cell::Cell;
use std::io::{self, Write};
use std::process::ExitCode;
use std::ptr::NonNull;
use std::rc::Rc;
use std::thread;
use std::time::Instant;

use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType, CGRect};
use objc2_foundation::NSString;

use super::{
    Frame, Mask, Node, Options, RAW_WARNING, USAGE, UsageError, format_header, format_totals,
    random_key, walk,
};
use crate::ax::{self, attribute, request_accessibility};
use crate::record;

/// Runs the example with the arguments that follow the program name.
pub fn run(args: impl IntoIterator<Item = String>) -> ExitCode {
    match Options::parse(args) {
        Ok(options) if options.help => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(options) => match dump(&options) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Err(UsageError(message)) => {
            eprintln!("{message}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn dump(options: &Options) -> Result<(), String> {
    if options.raw {
        eprintln!("{RAW_WARNING}");
    }
    if !options.delay.is_zero() {
        thread::sleep(options.delay);
    }
    if !request_accessibility() {
        eprintln!("Accessibility is not granted: the tree will be missing until it is.");
    }
    ax::set_timeout();

    let key = random_key().map_err(|error| format!("cannot draw a hash key: {error}"))?;
    let mask = Mask::new(key, options.show.clone(), options.raw);

    autoreleasepool(|_| {
        let (bundle_id, pid) = target(options)?;
        // SAFETY: any process identifier is accepted; a stale one makes the
        // requests below fail with an error.
        let app = unsafe { AXUIElement::new_application(pid) };
        if options.manual_accessibility {
            set_manual_accessibility(&app);
        }
        let app = AxNode {
            element: app,
            failed_reads: Rc::default(),
        };
        let manual = app.read("AXManualAccessibility").and_then(boolean);
        let enhanced = app.read("AXEnhancedUserInterface").and_then(boolean);
        let window = front_window(&app).ok_or_else(|| {
            let bundle_id = record::text(&bundle_id).unwrap_or_else(|| "-".into());
            let failed = app.failed_reads.get();
            format!("no front window for {bundle_id} (pid {pid}), failed_reads={failed}")
        })?;
        let title = window.title();
        let frame = window.frame();
        let mut stdout = io::stdout().lock();
        for line in format_header(&bundle_id, pid, &title, frame, manual, enhanced, &mask) {
            writeln!(stdout, "{line}").map_err(|error| error.to_string())?;
        }
        let started = Instant::now();
        let walked = walk(&window, &mask, options.max_depth, options.max_nodes);
        let elapsed = started.elapsed();
        for line in &walked.lines {
            writeln!(stdout, "{line}").map_err(|error| error.to_string())?;
        }
        for line in format_totals(&walked, window.failed_reads.get(), elapsed) {
            writeln!(stdout, "{line}").map_err(|error| error.to_string())?;
        }
        Ok(())
    })
}

fn target(options: &Options) -> Result<(String, i32), String> {
    if let Some(bundle_id) = &options.bundle_id {
        let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(
            &NSString::from_str(bundle_id),
        );
        let chosen = apps
            .to_vec()
            .into_iter()
            .find(|app| app.isActive())
            .or_else(|| apps.to_vec().into_iter().next())
            .ok_or_else(|| format!("no running application with bundle id {bundle_id}"))?;
        let reported = chosen
            .bundleIdentifier()
            .map_or_else(|| bundle_id.clone(), |id| id.to_string());
        return Ok((reported, chosen.processIdentifier()));
    }
    let app = NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .ok_or_else(|| "no frontmost application".to_string())?;
    let bundle_id = app.bundleIdentifier().map_or_default(|id| id.to_string());
    Ok((bundle_id, app.processIdentifier()))
}

fn front_window(app: &AxNode) -> Option<AxNode> {
    let element = |name| {
        app.read(name)
            .and_then(|value| value.downcast::<AXUIElement>().ok())
    };
    element("AXFocusedWindow")
        .or_else(|| element("AXMainWindow"))
        .map(|window| app.sibling(window))
        .or_else(|| app.list("AXWindows").into_iter().next())
}

fn set_manual_accessibility(app: &AXUIElement) {
    // SAFETY: the attribute takes a boolean, and `app` is an application
    // element created in this process.
    let error = unsafe {
        app.set_attribute_value(
            &CFString::from_static_str("AXManualAccessibility"),
            CFBoolean::new(true).as_ref(),
        )
    };
    if error != AXError::Success {
        eprintln!(
            "AXManualAccessibility could not be set: AXError {}",
            error.0
        );
    }
}

fn boolean(value: CFRetained<CFType>) -> Option<bool> {
    value
        .downcast::<CFBoolean>()
        .ok()
        .map(|value| value.as_bool())
}

fn string(value: CFRetained<CFType>) -> Option<String> {
    value
        .downcast::<CFString>()
        .ok()
        .map(|value| value.to_string())
}

fn frame(value: CFRetained<CFType>) -> Option<Frame> {
    let value = value.downcast::<AXValue>().ok()?;
    let mut rect = CGRect::ZERO;
    // SAFETY: `rect` is a valid CGRect buffer, and `AXFrame` is a CGRect
    // AXValue when the element has a frame.
    let ok = unsafe { value.value(AXValueType::CGRect, NonNull::from(&mut rect).cast()) };
    ok.then_some(Frame {
        x: rect.origin.x,
        y: rect.origin.y,
        w: rect.size.width,
        h: rect.size.height,
    })
}

fn elements(value: CFRetained<CFType>) -> Vec<CFRetained<AXUIElement>> {
    let Ok(array) = value.downcast::<CFArray>() else {
        return Vec::new();
    };
    // SAFETY: every member of a CoreFoundation array is a CoreFoundation
    // object; the type of each is checked by the downcast below.
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(array) };
    array
        .iter()
        .filter_map(|value| value.downcast::<AXUIElement>().ok())
        .collect()
}

/// An element of the application. Reads that fail are counted for the whole
/// run, the search for the window included: they print like an absent
/// attribute, so the total is what tells them apart.
struct AxNode {
    element: CFRetained<AXUIElement>,
    failed_reads: Rc<Cell<usize>>,
}

impl AxNode {
    fn read(&self, name: &'static str) -> Option<CFRetained<CFType>> {
        match attribute(&self.element, name) {
            Ok(value) => Some(value),
            Err(AXError::NoValue | AXError::AttributeUnsupported) => None,
            Err(_) => {
                self.failed_reads.set(self.failed_reads.get() + 1);
                None
            }
        }
    }

    fn list(&self, name: &'static str) -> Vec<Self> {
        self.read(name)
            .map_or_default(elements)
            .into_iter()
            .map(|element| self.sibling(element))
            .collect()
    }

    /// Another element of the same run, with the same count.
    fn sibling(&self, element: CFRetained<AXUIElement>) -> Self {
        Self {
            element,
            failed_reads: Rc::clone(&self.failed_reads),
        }
    }
}

impl Node for AxNode {
    fn role(&self) -> Option<String> {
        self.read("AXRole").and_then(string)
    }

    fn subrole(&self) -> Option<String> {
        self.read("AXSubrole").and_then(string)
    }

    fn frame(&self) -> Option<Frame> {
        self.read("AXFrame").and_then(frame)
    }

    fn title(&self) -> String {
        self.read("AXTitle").and_then(string).unwrap_or_default()
    }

    fn value(&self) -> String {
        self.read("AXValue").and_then(string).unwrap_or_default()
    }

    fn description(&self) -> String {
        self.read("AXDescription")
            .and_then(string)
            .unwrap_or_default()
    }

    fn children(&self) -> Vec<Self> {
        self.list("AXChildren")
    }
}
