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

- [x] Test two simultaneous launches, login startup enabled and disabled, explicit quit, and restart while paused.
- [ ] Verify access on macOS, Windows, Linux with a tray, and Linux with no tray. The app must never become unreachable. Physical desktop checks remain open.
- [x] With a fake pending request, choose Pause. The Rust service must record the pause before the UI confirms it.
- [x] Confirm that opening the menu and updating the countdown do not start CLI processes.

### Evidence and remaining checks

Ubuntu 24.04 x64 with synthetic data. Rust tests race two launchers, round-trip login consent with a fake and exercise the Linux registration in a temporary home. A hung fake CLI remains pending while Pause commits to SQLite. The UI test holds back the host reply and verifies keyboard focus and the session-only warning. Fake time covers ordinary ticks, hidden windows and refresh at expiry.

Under Xvfb without an indicator library, two simultaneous launches produced one window. Settings handled Resume, Pause and Quit by keyboard. The app stayed paused after restart. A second launch exited and the first consumed its focus request during a SQLite write lock. With Ayatana AppIndicator and a simulated StatusNotifierWatcher, opening the exported menu left the fake CLI invocation count unchanged. Resume and Pause changed the menu label and Quit exited successfully.

Repeat on macOS, Windows and Linux with and without a status item host using a disposable user and fake CLIs.

1. Launch twice. Confirm one focused window. Check that both desktop options default off and that closing quits.
2. Where visible, open the menu by keyboard or secondary click. Check the status and all five actions. Confirm only Refresh requests new readings. Pause and quit, then launch again and confirm the pause.
3. On macOS and Windows enable Close to tray. Close, wait through a five-minute refresh interval and check for no periodic Codex call. Restore via Open. Hide again and relaunch to restore the same window. Repeat after losing the icon.
4. On Linux check Settings and Overview with and without the tray. Close to tray must be unavailable. Close and relaunch from the desktop launcher. Verify the window remains reachable.
5. In the disposable user only, enable Start at login and sign back in. Check for one window. Disable it, quit and sign back in to verify removal.

## References

[Tauri system tray](https://v2.tauri.app/learn/system-tray/) · [Autostart](https://v2.tauri.app/plugin/autostart/) · [Single instance](https://v2.tauri.app/plugin/single-instance/)
