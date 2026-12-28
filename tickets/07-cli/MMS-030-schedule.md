# MMS-030 · Plan schedules from the terminal

**Milestone** After the first release

**Requires** [MMS-028](MMS-028-status.md), [MMS-029](MMS-029-providers.md)

[Ticket index and shared requirements](../README.md)

## Outcome

Schedules can be shown, previewed, edited, skipped and switched off in a terminal, with the same rules and the same saved data as the Schedule page.

## Implementation

1. Add `mms-dispatch` to `crates/cli/Cargo.toml` and build `Arc<mms_dispatch::Schedules>` in `crates/cli/src/app.rs` with the same `Sources` as `schedule::manage` in `src-tauri/src/schedule.rs`: `paused` from `Store::preferences` (`Some(!scheduling)`, or `None` if unreadable), `zone` from `iana_time_zone::get_timezone`, `permission: Permission::of`, and `evidence: mms_providers::start_evidence`. Add fallible `try_store`, `try_setup` and `try_resume` helpers so schedule commands never hide an unreadable store.
2. Add shared `print_stdout` and `print_json` helpers in `crates/cli/src/output.rs` to report stdout write and JSON serialization failures without duplicating error handling.
3. Implement `mms schedule [show] [--message] [--json]` reading connected providers first, checking `View::readable`, printing the pause state, each subscription's hours, days, breaks, days off, request time, estimate, reserve, reminder, next request, skipped day, why automatic sending is unavailable, and `unplanned` entries (hiding the saved message unless `--message` is passed), or the serialized `View` with `--json`.
4. Implement `mms schedule set SUBSCRIPTION [options]` and `mms schedule preview SUBSCRIPTION [same options] [--learn] [--json]` sharing one clap `EditArgs` struct (`--start`, `--end`, `--zone`, `--days`, `--break`/`--no-breaks`, `--day-off`/`--no-days-off`, `--request HH:MM|auto`, `--active-minutes`, `--reserve`, `--message`, `--reminder on|off`). Exit with 2 if `set` receives no options; translate `Refused::Problems` field names (`breaks.0`, `days_off.0`, `active_minutes`, `weekdays`, etc.) into their CLI option names; print the next request (or why there is none) after saving, and print workdays, calculated first reset, estimated waiting with and without the request, optional local history comparison (`--learn`), and dry-run check for `preview`. Resolve `SUBSCRIPTION` by provider name and require `--allowance ID-START` (listing matching allowance ID prefixes) when a provider has multiple subscriptions.
5. Implement `mms schedule skip SUBSCRIPTION`, `mms schedule unskip SUBSCRIPTION`, `mms schedule off SUBSCRIPTION` and `mms schedule off --all` (exiting with 1 if `View::unsaved` remains true or the view is unreadable). Omit `enable` because automatic sending is locked for every provider.
6. Implement `mms pause` and `mms resume` updating only `Preferences::scheduling`, noting after `resume` that automatic sending is still not available and that an open desktop app keeps its own pause until resumed there.
7. Implement `mms suggest [--json]` reading connected providers first and printing `Schedules::suggestions` (which provider is out, confirmed capacity on other connected subscriptions, and the earliest confirmed reset).

## Acceptance tests

- [x] `set` with two options keeps the other saved values, and a wrong time is refused with its option name (`--start`) and saves nothing.
- [x] `preview` saves nothing.
- [x] `pause`, then a new process: `schedule --json` and the store both show the change.
- [x] `mms schedule`, `mms schedule preview codex --active-minutes 180` and `mms suggest` work against the real local CLIs on this computer without saving a schedule or sending any prompt.

## Verification

Debian GNU/Linux 13 (trixie) x86_64 with Rust 1.101.0, fake CLI integration tests, `mms-check`, and live read-only `mms schedule`, `mms schedule preview codex --active-minutes 180` and `mms suggest` runs against local Codex, Claude Code and OpenCode CLIs. No native macOS or Windows binary was tested here.
