# MMS-028 · Read subscriptions from the terminal

**Milestone** After the first release

**Requires** [MMS-009](../02-providers/MMS-009-refresh.md)

[Ticket index and shared requirements](../README.md)

## Outcome

`mms status` prints the plan, usage and reset times of every connected subscription in a terminal, without a window, Tauri or WebKit. It uses the same data folder as the desktop app and never damages what the app saved.

## Implementation

1. Add `crates/cli` (package `mms-cli`, binary `mms`) with `clap` derive arguments, depending only on the workspace library crates and never on `src-tauri` or `tauri`.
2. Add a shared start-up module that opens `dirs::data_dir()/com.ankojh.milkmysub` through `Store::open` in a `Ledger`, creates `Catalog`, `Codex`, `Claude`, `OpenCode` and `Refresher`, restores saved CLI choices, switches on connected providers concurrently without taking the desktop instance lock, and calls `Catalog::shut_down` on exit and on Ctrl+C (exit 130).
3. Implement `mms status [PROVIDER] [--json]` with provider names `codex`, `claude`, and `opencode`. Show each subscription's provider, account label, plan, period, percentage used, local reset time with time left, staleness reason, missing-field reasons, and any provider problem alongside what is still known. Never print 0% for an unknown value. With nothing connected, name `mms connect` and exit 0. With `--json`, print only the serialized `Subscriptions` payload on stdout.
4. Keep exit codes and streams consistent: 0 on success, 1 on failure or refusal, 2 on wrong usage, data on stdout, errors on stderr, and no panic on a closed stdout pipe. Print the reason and recovery step when the store is `Unavailable`.
5. Update `StatusLine::runs()` so a helper installed by another copy (such as the desktop app) counts as running when the command is ours, its helper file exists, and it writes to this app's data folder, without changing `look()` or what the window shows.

## Acceptance tests

- [x] `mms status --json` for a connected fake Codex returns the usage that the fake CLI reported.
- [x] Claude limits saved through a helper in another folder than `mms` remain intact and readable after `mms status`.
- [x] `cargo tree -p mms-cli` shows no `tauri`, `wry` or `webkit`.
- [x] `mms status` runs against the real sign-ins on this computer without sending any prompt.

## Verification

Debian GNU/Linux 13 (trixie) x86_64 with Rust 1.101.0, fake CLI integration tests, and a live read-only `mms status` check against local Codex, Claude Code and OpenCode sign-ins. No native macOS or Windows binary was tested here.
