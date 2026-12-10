//! The Accessibility calls shared by the collector and the probe.

use std::ptr::{self, NonNull};

use objc2_application_services::{
    AXError, AXIsProcessTrustedWithOptions, AXUIElement, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFRetained, CFString, CFType};

use crate::sampler::AX_TIMEOUT;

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
