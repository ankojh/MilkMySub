//! The only unsafe code of this crate.
use std::time::Duration;
use windows_sys::Win32::{
    System::SystemInformation::GetTickCount,
    UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
};

pub fn elapsed() -> Option<Duration> {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `last` is valid for writes and has its size, as the call requires.
    if unsafe { GetLastInputInfo(&mut last) } == 0 {
        return None;
    }
    // SAFETY: It has no arguments and no requirements. It has to come second,
    // so that it is not older than the input.
    super::ticks(unsafe { GetTickCount() }, last.dwTime)
}
