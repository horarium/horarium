//! The main run loop, for programs that have no other.

use std::thread;
use std::time::{Duration, Instant};

use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};

/// Runs the run loop of the current thread for `duration`. Called on the main
/// thread, it lets `NSWorkspace` learn about application switches.
pub fn run_main_loop(duration: Duration) {
    wait_until(Instant::now() + duration);
}

/// Runs the run loop until `deadline`.
pub(crate) fn wait_until(deadline: Instant) {
    let left = deadline.saturating_duration_since(Instant::now());
    // SAFETY: reading a constant exported by CoreFoundation.
    let mode = unsafe { kCFRunLoopDefaultMode };
    CFRunLoop::run_in_mode(mode, left.as_secs_f64(), false);
    // The call returns at once when the loop has nothing to wait for.
    thread::sleep(deadline.saturating_duration_since(Instant::now()));
}
