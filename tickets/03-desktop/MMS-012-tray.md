# MMS-012 · Support tray controls, login startup, and a window fallback

**Milestone** First release

**Requires** [MMS-011](../03-desktop/MMS-011-overview.md)

[Ticket index and shared requirements](../README.md)

## Outcome

The app can run quietly while the user works. Every supported desktop has an accessible way to open, pause, and quit the app.

## Implementation

1. Add a macOS menu bar item, a Windows notification area icon, and a Linux status item where the desktop supports one. Provide menu actions for Open, Refresh, Pause, Resume, and Quit. Include the next event or current pause state.
2. Make the native menu usable without hover or left-click behavior. On Linux, keep a normal window and application launcher available when the tray is absent or uncertain.
3. Implement one instance per OS user. A second launch focuses the existing window. Route pause and resume through a shared Rust control service. Persist pause across restarts. Do not allow Resume to enable an unconfigured account.
4. Make start at login and close to tray explicit settings. Explain that Quit stops scheduling. Register login startup only with user consent and provide removal. Never install a privileged service.
5. Distinguish closing, hiding, signing out, and quitting. Cancel timers and close child processes on shutdown. Keep a visible recovery route after a tray failure.

## Acceptance tests

- [ ] Test two simultaneous launches, login startup enabled and disabled, explicit quit, and restart while paused.
- [ ] Verify access on macOS, Windows, Linux with a tray, and Linux with no tray. The app must never become unreachable.
- [ ] With a fake pending request, choose Pause. The Rust service must record the pause before the UI confirms it.
- [ ] Confirm that opening the menu and updating the countdown do not start CLI processes.

## References

[Tauri system tray](https://v2.tauri.app/learn/system-tray/) · [Autostart](https://v2.tauri.app/plugin/autostart/) · [Single instance](https://v2.tauri.app/plugin/single-instance/)
