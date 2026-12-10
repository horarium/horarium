//! The Apple Events sent to browsers. They are built by hand, without
//! `AppleScript`: `NSAppleScript` may run on the main thread only, and these are
//! sent from the collector's own thread.
//!
//! The four-character codes are those of the browsers' scripting dictionaries.

use horarium_collector_api::Automation;
use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::NSWorkspace;
use objc2_core_services::AEDeterminePermissionToAutomateTarget;
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventSendOptions, NSString};

use crate::AeFailure;
use crate::sampler::AE_TIMEOUT;

const fn code(name: [u8; 4]) -> u32 {
    u32::from_be_bytes(name)
}

const CORE_SUITE: u32 = code(*b"core");
const GET_DATA: u32 = code(*b"getd");
const DIRECT_OBJECT: u32 = code(*b"----");
const ERROR_NUMBER: u32 = code(*b"errn");
const OBJECT_SPECIFIER: u32 = code(*b"obj ");
const WANT: u32 = code(*b"want");
const FROM: u32 = code(*b"from");
const FORM: u32 = code(*b"form");
const DATA: u32 = code(*b"seld");
const BY_INDEX: u32 = code(*b"indx");
const BY_PROPERTY: u32 = code(*b"prop");
const PROPERTY: u32 = code(*b"prop");
const WINDOW: u32 = code(*b"cwin");
/// `name` of a window.
const NAME: u32 = code(*b"pnam");
/// `mode` of a Chromium window.
const MODE: u32 = code(*b"mode");
/// `active tab` of a Chromium window.
const ACTIVE_TAB: u32 = code(*b"acTa");
/// `URL` of a Chromium tab.
const CHROMIUM_URL: u32 = code(*b"URL ");
/// `current tab` of a Safari window.
const CURRENT_TAB: u32 = code(*b"cTab");
/// `URL` of a Safari tab.
const SAFARI_URL: u32 = code(*b"pURL");
const ANY: u32 = code(*b"****");

/// `errAEEventNotPermitted`.
const NOT_PERMITTED: i32 = -1743;
/// `errAEEventWouldRequireUserConsent`.
const WOULD_REQUIRE_CONSENT: i32 = -1744;

/// An object specifier: the `want` of `container` that `form` and `data` name.
fn specifier(
    want: u32,
    container: &NSAppleEventDescriptor,
    form: u32,
    data: &NSAppleEventDescriptor,
) -> Option<Retained<NSAppleEventDescriptor>> {
    let record = NSAppleEventDescriptor::recordDescriptor();
    record.setDescriptor_forKeyword(&NSAppleEventDescriptor::descriptorWithTypeCode(want), WANT);
    record.setDescriptor_forKeyword(container, FROM);
    record.setDescriptor_forKeyword(&NSAppleEventDescriptor::descriptorWithEnumCode(form), FORM);
    record.setDescriptor_forKeyword(data, DATA);
    record.coerceToDescriptorType(OBJECT_SPECIFIER)
}

fn property(
    name: u32,
    container: &NSAppleEventDescriptor,
) -> Option<Retained<NSAppleEventDescriptor>> {
    specifier(
        PROPERTY,
        container,
        BY_PROPERTY,
        &NSAppleEventDescriptor::descriptorWithTypeCode(name),
    )
}

fn front_window() -> Option<Retained<NSAppleEventDescriptor>> {
    specifier(
        WINDOW,
        &NSAppleEventDescriptor::nullDescriptor(),
        BY_INDEX,
        &NSAppleEventDescriptor::descriptorWithInt32(1),
    )
}

fn failure(number: i64) -> AeFailure {
    if number == i64::from(NOT_PERMITTED) {
        AeFailure::NotPermitted
    } else {
        AeFailure::NoAnswer
    }
}

/// The text of `object` in the process `pid`.
fn get(pid: i32, object: &NSAppleEventDescriptor) -> Result<String, AeFailure> {
    let target = NSAppleEventDescriptor::descriptorWithProcessIdentifier(pid);
    // The two numbers are `kAutoGenerateReturnID` and `kAnyTransactionID`.
    let event =
        NSAppleEventDescriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
            CORE_SUITE,
            GET_DATA,
            Some(&target),
            -1,
            0,
        );
    event.setParamDescriptor_forKeyword(object, DIRECT_OBJECT);
    let reply = event
        .sendEventWithOptions_timeout_error(
            NSAppleEventSendOptions::WaitForReply,
            AE_TIMEOUT.as_secs_f64(),
        )
        .map_err(|error| failure(error.code() as i64))?;
    if let Some(number) = reply.paramDescriptorForKeyword(ERROR_NUMBER)
        && number.int32Value() != 0
    {
        return Err(failure(i64::from(number.int32Value())));
    }
    reply
        .paramDescriptorForKeyword(DIRECT_OBJECT)
        .and_then(|value| value.stringValue())
        .map(|text| text.to_string())
        .ok_or(AeFailure::NoAnswer)
}

pub(crate) fn window_mode(pid: i32) -> Result<String, AeFailure> {
    autoreleasepool(|_| {
        let mode = front_window().and_then(|window| property(MODE, &window));
        get(pid, &*mode.ok_or(AeFailure::NoAnswer)?)
    })
}

pub(crate) fn window_name(pid: i32) -> Result<String, AeFailure> {
    autoreleasepool(|_| {
        let name = front_window().and_then(|window| property(NAME, &window));
        get(pid, &*name.ok_or(AeFailure::NoAnswer)?)
    })
}

pub(crate) fn tab_url(pid: i32, safari: bool) -> Result<String, AeFailure> {
    let (tab, url) = if safari {
        (CURRENT_TAB, SAFARI_URL)
    } else {
        (ACTIVE_TAB, CHROMIUM_URL)
    };
    autoreleasepool(|_| {
        let address = front_window()
            .and_then(|window| property(tab, &window))
            .and_then(|tab| property(url, &tab));
        get(pid, &*address.ok_or(AeFailure::NoAnswer)?)
    })
}

/// The Automation state of one browser, without a prompt and without launching
/// it.
pub(crate) fn automation(bundle_id: &str) -> Automation {
    autoreleasepool(|_| {
        let identifier = NSString::from_str(bundle_id);
        if NSWorkspace::sharedWorkspace()
            .URLForApplicationWithBundleIdentifier(&identifier)
            .is_none()
        {
            return Automation::NotInstalled;
        }
        let target = NSAppleEventDescriptor::descriptorWithBundleIdentifier(&identifier);
        // SAFETY: the pointer is the descriptor's own, valid while `target`
        // lives; with the last argument false the call shows nothing.
        let status =
            unsafe { AEDeterminePermissionToAutomateTarget(target.aeDesc(), ANY, ANY, false) };
        match status {
            0 => Automation::Granted,
            NOT_PERMITTED => Automation::Denied,
            WOULD_REQUIRE_CONSENT => Automation::NotDetermined,
            // `procNotFound`: the system can only tell while the browser runs.
            _ => Automation::Unknown,
        }
    })
}
