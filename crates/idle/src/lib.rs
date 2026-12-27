//! How long nobody has used this computer, and nothing else.
//!
//! Each system is asked for one duration. Nothing here can see a key, a
//! pointer position, a window or the screen, nothing listens for input, and no
//! system asks the user for a permission. Every doubt is `None`, which blocks.
#![deny(unsafe_code)]
#[cfg(any(not(target_os = "linux"), test))]
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

/// The time since the last input. `None` when the system gives no safe answer.
/// It may wait a short time for that answer, so call it off the UI thread.
#[cfg(target_os = "macos")]
pub fn elapsed() -> Option<Duration> {
    use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
    // `kCGAnyInputEventType`. The combined state has every device, and also
    // input from a remote session.
    let any = CGEventType(u32::MAX);
    let state = CGEventSourceStateID::CombinedSessionState;
    seconds(CGEventSource::seconds_since_last_event_type(state, any))
}

#[cfg(target_os = "linux")]
pub use linux::elapsed;
#[cfg(windows)]
pub use windows::elapsed;

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn elapsed() -> Option<Duration> {
    None
}

#[cfg(any(target_os = "macos", test))]
fn seconds(seconds: f64) -> Option<Duration> {
    // Also refuses what is negative or not a number.
    Duration::try_from_secs_f64(seconds).ok()
}

/// Both are milliseconds since the start of Windows, and start again at zero
/// after 49.7 days. A difference of more than half of that is an input after
/// `now` was read, not a very long time without one.
#[cfg(any(windows, test))]
fn ticks(now: u32, input: u32) -> Option<Duration> {
    let passed = now.wrapping_sub(input);
    (passed <= u32::MAX / 2).then(|| Duration::from_millis(passed.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_doubtful_answer_is_unknown() {
        assert_eq!(seconds(1.5), Some(Duration::from_millis(1500)));
        for wrong in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(seconds(wrong), None);
        }
        assert_eq!(ticks(1500, 500), Some(Duration::from_secs(1)));
        assert_eq!(ticks(400, u32::MAX - 599), Some(Duration::from_secs(1)));
        assert_eq!(ticks(500, 501), None);
    }
}
