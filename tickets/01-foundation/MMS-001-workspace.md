# MMS-001 · Create the Rust workspace and desktop shell

**Milestone** First release

**Requires** None

[Ticket index and shared requirements](../README.md)

## Outcome

A developer can start the same app on macOS, Linux, and Windows. A user can open it without an account or a provider CLI.

## Implementation

1. Use stable Rust, Cargo workspaces, Tauri 2, React, TypeScript, and Vite. Check in lockfiles. Record the tested tool versions and the minimum OS versions in the root README.
2. Separate the pure domain, SQLite storage, provider adapters, scheduler, and desktop host. Keep Tauri and OS calls out of the domain. Give each component a test target.
3. Add a window with Overview, Schedule, Activity, and Settings routes. Show a useful empty state and an app version from Rust. Use local assets only.
4. Expose typed Tauri commands and events. Deny general shell, file, and network access from the webview. Keep the Tauri capability list small. Configure a content security policy for local assets.
5. Provide one development command, one verification command, and a troubleshooting guide for native prerequisites. Do not require a Python installation. Record any future need for Python in a design note.
6. Add pull request jobs for Rust format, Clippy, tests, frontend type checks, and a desktop build on all three OS families. Use read-only repository permissions.

## Acceptance tests

- [x] From a clean checkout, follow the README and start the app with no CLI, no provider login, and no network after dependency installation.
- [x] Run the test suite without a display for the domain crates. Verify that the webview cannot execute an arbitrary command.
- [ ] Attach build results for each OS. Record any platform that still needs a test. Linux passed locally. macOS and Windows await the [Verify workflow](https://github.com/ankojh/MilkMySub/actions/workflows/verify.yml).

## Reference

[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) · [Tauri capabilities](https://v2.tauri.app/security/capabilities/)
