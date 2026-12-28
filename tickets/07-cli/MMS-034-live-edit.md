# MMS-034 · Change everything inside the running app

**Milestone** After the first release

**Requires** [MMS-033](MMS-033-live.md)

[Ticket index and shared requirements](../README.md)

## Outcome

Set up providers, edit schedules, filter activity and manage reminders, history and diagnostics from an open `mms` session.

## Implementation

1. Match the window on first start. Check all three providers concurrently and save each connection that answers. This approved change replaces the proposed offer to connect. Pressing `g` finishes setup. A disconnected provider stays off until explicitly reconnected.
2. Add Settings for checking, connecting, disconnecting and choosing a CLI. Share path inspection and confirmation with `mms use`. Include quiet hours, notification details, a test reminder, history retention, clearing and report export. Confirm deletion and overwrite.
3. Edit every schedule field alongside a scrollable preview with validation, estimates and optional local history. Keep a conflicting draft until the user chooses to load the saved revision or discard changes. Support skip, restore and switch off from the list.
4. Add Activity filters for provider, outcome and dates. Show current keys, time zones and the reason when no request is planned.
5. Keep drafts separate from snapshots. Run checks, previews, reports and writes off the drawing thread, match replies to their requests and update the worker’s saved state after writes. Handle key presses and single-line bracketed paste, and move the cursor by grapheme and display width.

## Acceptance tests

- [x] Letters including `q` and `p` in a text field enter text without invoking commands.
- [x] A real save based on an older revision returns `Refused::Outdated` and keeps the draft.

## Verification

Linux, 80×24 pseudo-terminal, temporary home and fake Codex. Verified first start, disconnect and reconnect, installation confirmation, schedule creation, preview, validation, edit, skip, restore, switch off and conflict recovery. Also verified quiet hours, a test reminder, history reduction and clearing, diagnostics export and overwrite confirmation, Activity filters, paste, resize and restart. Expected and observed model requests were both zero.

Repository checks passed. The Linux CLI dependency tree excludes Tauri, Wry, WebKit, zbus and Tokio. Native Windows and macOS runs remain unverified.
