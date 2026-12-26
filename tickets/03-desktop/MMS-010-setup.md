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

- [ ] Test a clean computer, two active CLIs, an expired login, a removed executable, and a changed account. A user can finish setup in each state.
- [ ] A signed-in user can view the first available subscription without typing a secret or a path. A disconnected account stops automatic refresh.
- [ ] Use only a keyboard to complete the flow. Verify clear focus, labels, retry status announcements, and no trapped focus.
- [ ] Record the first-run steps on all three platforms with synthetic or masked accounts.
