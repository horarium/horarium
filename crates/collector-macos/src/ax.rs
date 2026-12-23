//! The Accessibility calls shared by the collector and the probe.

use std::ffi::c_void;
use std::ptr::{self, NonNull};

use objc2_application_services::{
    AXCopyMultipleAttributeOptions, AXError, AXIsProcessTrustedWithOptions, AXUIElement, AXValue,
    AXValueType, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFType, CGRect,
};

use crate::sampler::AX_TIMEOUT;

/// The most children of one element that are looked at.
const MAX_CHILDREN: isize = 200;

/// Applies [`AX_TIMEOUT`] to every element this process creates.
pub(crate) fn set_timeout() {
    // SAFETY: the system-wide element sets the timeout for every element this
    // process creates; the call has no other precondition.
    unsafe { AXUIElement::new_system_wide().set_messaging_timeout(AX_TIMEOUT.as_secs_f32()) };
}

/// Whether Accessibility is granted. On first use this also shows the system
/// dialog that asks for it.
#[must_use]
pub fn request_accessibility() -> bool {
    // SAFETY: reading a constant exported by the framework.
    let prompt = unsafe { kAXTrustedCheckOptionPrompt };
    let options = CFDictionary::from_slices(&[prompt], &[CFBoolean::new(true)]);
    // SAFETY: the dictionary holds the one documented key with a boolean.
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
}

pub(crate) fn attribute(
    element: &AXUIElement,
    name: &'static str,
) -> Result<CFRetained<CFType>, AXError> {
    let mut value: *const CFType = ptr::null();
    // SAFETY: `value` is a valid place for the result.
    let error = unsafe {
        element.copy_attribute_value(&CFString::from_static_str(name), NonNull::from(&mut value))
    };
    // SAFETY: a non-null result is one reference handed over to the caller,
    // also when an error comes with it, so it is taken over before the error is
    // checked and released if unused.
    let value = NonNull::new(value.cast_mut()).map(|value| unsafe { CFRetained::from_raw(value) });
    match value {
        _ if error != AXError::Success => Err(error),
        Some(value) => Ok(value),
        None => Err(AXError::NoValue),
    }
}

/// The children of `element`, at most [`MAX_CHILDREN`]; none when it cannot be
/// asked.
pub(crate) fn children(element: &AXUIElement) -> Vec<CFRetained<AXUIElement>> {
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

/// The role (`AXRole`) and place (`AXFrame`) of `element`, asked for in one
/// request. The place is in screen points with `y` growing downwards. An
/// attribute the element does not give is `None`: the system puts an `AXValue`
/// that holds the error, or a null, in its place, and neither passes the type
/// check.
pub(crate) fn role_and_frame(element: &AXUIElement) -> (Option<String>, Option<CGRect>) {
    let names = CFArray::from_retained_objects(&[
        CFString::from_static_str("AXRole"),
        CFString::from_static_str("AXFrame"),
    ]);
    let mut values: *const CFArray = ptr::null();
    // SAFETY: the array holds `CFString`s, which is what attribute names are,
    // and `values` is a valid place for the result. Without options a missing
    // attribute does not fail the request.
    let error = unsafe {
        element.copy_multiple_attribute_values(
            names.as_opaque(),
            AXCopyMultipleAttributeOptions(0),
            NonNull::from(&mut values),
        )
    };
    let Some(values) = NonNull::new(values.cast_mut()) else {
        return (None, None);
    };
    // SAFETY: the function hands over one reference to the array.
    let values = unsafe { CFRetained::from_raw(values) };
    if error != AXError::Success {
        return (None, None);
    }
    // SAFETY: every member of a CoreFoundation array is a CoreFoundation
    // object; the type of each is checked by the downcasts below.
    let values = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(values) };
    // One value for each name, in the order of the names.
    let mut values = values.iter();
    let role = values
        .next()
        .and_then(|value| value.downcast::<CFString>().ok())
        .map(|role| role.to_string());
    let frame = values
        .next()
        .and_then(|value| value.downcast::<AXValue>().ok())
        .and_then(|value| rect(&value));
    (role, frame)
}

/// The rectangle in `value`; `None` when it holds something else.
fn rect(value: &AXValue) -> Option<CGRect> {
    let mut rect = CGRect::default();
    // SAFETY: `rect` is a valid place for a `CGRect`, the type asked for; a
    // value of another type makes the call return false and write nothing.
    let read = unsafe {
        value.value(
            AXValueType::CGRect,
            NonNull::from(&mut rect).cast::<c_void>(),
        )
    };
    read.then_some(rect)
}

/// Sets `AXManualAccessibility` on the application, which makes an Electron
/// application build the tree of its web content. The result is not checked:
/// an application without the attribute simply refuses.
pub(crate) fn enable_web_content(pid: i32) {
    // SAFETY: any process identifier is accepted; a stale one makes the
    // request fail with an error.
    let application = unsafe { AXUIElement::new_application(pid) };
    // SAFETY: the value is a boolean, which is what the attribute takes.
    let _ = unsafe {
        application.set_attribute_value(
            &CFString::from_static_str("AXManualAccessibility"),
            CFBoolean::new(true),
        )
    };
}
