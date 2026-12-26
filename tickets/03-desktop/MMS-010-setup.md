# MMS-010 · Connect existing CLI accounts on first launch

**Milestone** First release

**Requires** [MMS-006](../02-providers/MMS-006-codex.md), [MMS-007](../02-providers/MMS-007-claude.md), [MMS-009](../02-providers/MMS-009-refresh.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A user with a supported CLI login can reach a useful overview without entering credentials, choosing a model, or editing a file.

## Implementation

1. Build a first-run view that starts read-only discovery. Render each result as it arrives. Distinguish missing, incompatible, signed out, connected, limited data, and offline states. Never hold the entire view open for one slow CLI.
2. Show the CLI name, verified plan, masked account label, and available functions. Allow users to select a different detected installation or locate an executable with a native file picker.
3. Offer one recovery action for each issue. Link to official installation instructions, show a verified sign-in command to run in a terminal, or provide a retry action. Recheck when the app regains focus.
4. Keep a useful empty state. Allow the user to skip setup and return from Settings. Explain optional Claude usage integration before requesting any change. Provide a way to disconnect without logging the user out of the CLI.
5. Keep scheduling off until the user previews and enables it for a specific account. Save completed setup locally. Reflect a new CLI installation without an app reinstall.

## Acceptance tests

- [x] Test a clean computer, two active CLIs, an expired login, a removed executable, and a changed account. A user can finish setup in each state.
- [x] A signed-in user can view the first available subscription without typing a secret or a path. A disconnected account stops automatic refresh.
- [x] Use only a keyboard to complete the flow. Verify clear focus, labels, retry status announcements, and no trapped focus.
- [ ] Record the first-run steps on all three platforms with synthetic or masked accounts. See Verify logs for automated coverage. Native desktop walkthroughs remain unverified.

## First-run record

Each platform’s Verify log records the same synthetic steps under `src/Setup.test.tsx` and the desktop host tests. The UI runs in jsdom and the host uses a mock webview with a fake Codex executable. No real accounts or model requests are involved.

1. Launch with empty settings. Check the three missing states, then return after installing a CLI. Skip setup and verify focus moves to Overview.
2. Launch with Codex signed in and Claude Code delayed. Read Codex first, then check both plans or limits in Overview. Repeat with an expired login, a removed executable and an account switch.
3. Tab to Check, press Enter and observe the live status. Disconnect and reconnect by keyboard, then tab past the last button and return with Shift+Tab to finish.
4. In the host tests, choose a located executable, reopen, remove it and verify there is no fallback. Reopen a disconnected provider and verify no refresh occurs. Scheduling stays off.

Also checked on Ubuntu 24.04 x64 in Chromium with a simulated desktop bridge at 520 × 420. Tab reached every setup control with a visible 3 px outline. Enter retried Codex and completed setup, leaving the Overview heading focused.
