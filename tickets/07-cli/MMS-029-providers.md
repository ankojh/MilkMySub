# MMS-029 · Connect providers from the terminal

**Milestone** After the first release

**Requires** [MMS-028](MMS-028-status.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A user without a desktop session can complete provider setup in a terminal: inspect installed CLIs, connect or disconnect providers, choose a specific CLI installation, and set up or remove the Claude Code status line helper.

## Implementation

1. Move `InstallPage` (`address()` and `From<ProviderId>`) from `src-tauri/src/setup.rs` into `mms-providers` and re-export it in `src-tauri` so both the desktop host and `mms` share the official install URLs without making `mms` depend on `src-tauri`.
2. Move shared provider names, snapshot formatting and problem texts from `crates/cli/src/status.rs` into `crates/cli/src/format.rs`, extend `App` in `crates/cli/src/app.rs` to expose the adapters and setup state, and add terminal confirmation helpers in `crates/cli/src/output.rs`.
3. Implement `mms providers [--json]` to list each provider's connection state and every installation from `Catalog::discover` (1-based number, path, resolved path when different, version, status, in-use marker), printing the official install address when no CLI is found, or a JSON array of `{ provider, connected, installations }`.
4. Implement `mms connect [PROVIDER]` through `Refresher::check`, saving `connected` only when a check turns the provider on, printing sign-in, plan, limits or next steps, and exiting 1 only if a named provider did not connect or none of the three did. Implement `mms disconnect PROVIDER` to save `connected = false` while noting that the CLI stays signed in and history stays.
5. Implement `mms use PROVIDER PATH [--yes]` using `Catalog::locate` and `Catalog::select` to save the chosen installation through `Store::save_chosen`. For paths outside the known folders, show the resolved path and require terminal confirmation or `--yes`, refusing without running an unconfirmed file. Print a note after `connect`, `disconnect` and `use` that an open desktop app keeps its own connection list until restart.
6. Add `StatusLine::for_cli` reusing the `keep` copy logic so looking creates no files and only `StatusLine::change(Change::Add, ..)` copies the running `mms` binary to `<app_data>/cli-helper/milkmysub-status-line` (`.exe` on Windows). When `mms` starts under that filename, invoke `mms_providers::pass_limits()` before CLI argument parsing. Implement `mms status-line [add|remove] [--yes]` with preview and confirmation, clear `Refused` and `Manual` messages, and no-op detection when a desktop app helper already runs and writes to the same data folder.

## Acceptance tests

- [x] `connect codex`, then `status --json`, then `disconnect codex`: the subscription appears and then is gone.
- [x] `use` with an unfamiliar path and without `--yes` is refused, and the file was never run.
- [x] `status-line add --yes` and then `remove --yes` leave a settings file with an existing status line command byte-identical, and the installed helper started under its name stores a sample (`#[cfg(unix)]`, because `StatusLine::plan` marks wrapping an existing status line command as `Manual::WindowsShell` on Windows).
- [x] `mms providers` and `mms connect` work against the real local CLIs on this computer without modifying `~/.claude`, `~/.codex`, or sending any prompt.

## Verification

Debian GNU/Linux 13 (trixie) x86_64 with Rust 1.101.0, fake CLI integration tests, `mms-check`, and live read-only `mms providers` and `mms connect` runs against local Codex, Claude Code and OpenCode CLIs. No native macOS or Windows binary was tested here.
