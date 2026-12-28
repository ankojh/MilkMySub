# MMS-032 · Read Claude limits without a status line

**Milestone** After the first release

**Requires** [MMS-031](MMS-031-activity.md)

[Ticket index and shared requirements](../README.md)

## Outcome

`mms status` shows Claude Code's 5-hour and weekly limits with nothing added to Claude Code's settings. The CLI has no status line command any more.

## Implementation

1. Read Claude Code limits directly in `crates/providers/src/claude.rs` by running `claude -p "/usage" --output-format json --safe-mode --strict-mcp-config --no-session-persistence` through the process runner (`TZ=UTC`, empty working folder, time and output caps, and no inherited API keys or cloud credentials) after `auth status --json` shows a first-party subscription sign-in.
2. Gate `-p "/usage"` strictly on discovered version 2.1.358 or later (`supports_usage_command`, rejecting prereleases of `2.1.358` and unknown versions). Older or unknown versions are never started with `-p`, leave limits missing with `NoLimits::OlderCli`, and direct the user to update Claude Code.
3. Parse stdout strictly (ignoring stderr warnings): accept only `type == "result"`, `subtype == "success"`, `is_error == false`, and `num_turns == 0`; read only `Current session:` and `Current week (all models):` lines in either order before `What's contributing`; parse UTC resets without a year and with optional minutes on the hour (`5am`, `7:30am`), picking the next such instant after the reading (including across New Year); treat any other line form as not reported; discard all other text without storing or logging it.
4. Verify account binding by checking `auth status --json` before and after `/usage` and keeping limits only when the sign-in did not change and `credential_expires_at` matches `loginExpiresAt`. Keep automatic starts locked without changing `Permission`, `start_evidence`, or the locked print command.
5. Enable periodic five-minute refreshes for Claude Code when the CLI version supports `/usage` via `Capabilities::refresh`, keeping `Refresher::tick` and `Refresher::settle` active for 2.1.358+ and falling back to desktop `samples` only when `/usage` gives no limits (direct `/usage` readings win over `samples`).
6. Remove the status line from the CLI: delete `crates/cli/src/status_line.rs`, `mms status-line`, running `mms` as the status-line helper binary, `StatusLine::for_cli` / `cli-helper` copy logic in `crates/providers/src/status_line.rs`, and their tests and docs. Remove status-line references from CLI `connect`, `status`, and `disconnect`.
7. Keep the desktop app's optional `milkmysub-status-line` helper only as a fallback when `/usage` gives no limits, update `fixtures/claude-account-v1.json`, `src/contracts.ts`, `src-tauri/src/main.rs`, and the desktop UI texts (`src/Claude.tsx`, `src/Overview.tsx`, `src/StatusLine.tsx`) so they no longer say the helper is required.
8. Update `docs/providers/claude-code.md`, `docs/providers/README.md`, `README.md`, `docs/user-guide.md`, and `tickets/README.md`.

## Acceptance tests

- [x] With the fake CLI, the `/usage` answer produces both limits with the right UTC resets, including across New Year, and a changed line yields "not reported" for that limit only.
- [x] With the fake CLI, a CLI older than 2.1.358 is never started with `-p`.
- [x] Tests of the removed CLI status-line command and `StatusLine::for_cli` / `cli-helper` lifecycle are deleted.
- [x] `mms connect claude` and `mms status claude` show both limits against the real Claude Code 2.1.358 sign-in while `~/.claude/settings.json` still does not exist.

## Verification

Debian GNU/Linux 13 (trixie) x86_64 with Rust 1.101.0, fake CLI unit and integration tests, full repository verification (`npm run verify`), and live `mms connect claude`, `mms status claude`, and `mms status` runs against Claude Code 2.1.358 with no `~/.claude/settings.json`. No native macOS or Windows binary was tested here.
