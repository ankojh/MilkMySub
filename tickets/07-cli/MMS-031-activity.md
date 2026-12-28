# MMS-031 · Activity, history, report and the guide

**Milestone** After the first release

**Requires** [MMS-030](MMS-030-schedule.md)

[Ticket index and shared requirements](../README.md)

## Outcome

The rest of what the window shows is available in a terminal, and a new user can install and use `mms` from the guide alone.

## Implementation

1. Implement `mms activity [--provider P] [--outcome O] [--from DATE] [--until DATE] [--limit N] [--json]` in `crates/cli/src/activity.rs` using `Schedules::activity`, newest first with 20 rows by default. Validate `--from` and `--until` (`YYYY-MM-DD`, exit 2 on invalid dates), read no provider, surface unreadable storage with exit 1, format each row with workday, provider, account label, planned and sent times, outcome, optional reset, and reason with next step, report when more entries exist or when the list is empty, and print the serialized `Rows` with `--json`.
2. Implement `mms report [--output FILE] [--force]` in `crates/cli/src/report.rs` reading connected providers first, verifying store readability before calling `Schedules::report(Access::Unknown)`, printing or writing the exact report text, and refusing to overwrite an existing file without `--force`.
3. Implement `mms history`, `mms history keep DAYS [--yes]` and `mms history clear [--yes]` in `crates/cli/src/history.rs` reading no provider. `keep` uses `Schedules::keep_for` and asks for confirmation when shortening retention (since older readings are deleted at once). `clear` uses `Schedules::clear`, states what it deletes and what stays, and asks first. Both refuse without a terminal unless `--yes` is passed, and report storage failures with exit 1.
4. Add the "Use the command line" section to `docs/user-guide.md` covering installation (`cargo install --locked --path crates/cli`), first setup, one verified example per command, `--json`, exit codes, running alongside the desktop app, and the five-minute polling guidance for `mms status`. Shorten `README.md`'s "Command line" section into an overview linking to the guide and fix the pause/resume desktop app notes in both `crates/cli/src/schedule.rs` and `README.md`.
5. Clean up `crates/cli` and the CLI status-line helper lifecycle:
   - Consolidate output, JSON, confirmation and unavailable-storage reporting on `output::print_stdout`, `output::print_json`, `output::require_confirm` and `app::report_unavailable`, and share `format::format_moment` and `status_line::confirm_change`.
   - Move `status`, `providers`, `connect`, `disconnect` and `use` onto `App::try_setup`, `App::try_resume` and `App::try_store`, removing `App::setup`, `App::resume`, `App::with_store` and `App::resume_with`.
   - In `crates/providers/src/status_line.rs` and `crates/cli/src/status_line.rs`, make `mms status-line add` replace `cli-helper/milkmysub-status-line` when already installed if the running `mms` binary differs without changing Claude Code's settings, and make `mms status-line remove` delete that helper copy after saving settings (ignoring deletion errors so a running binary on Windows cannot fail removal).

## Acceptance tests

- [x] `history clear` without a terminal and without `--yes` is refused and deletes nothing; with `--yes` the readings are gone and the saved schedule stays.
- [x] `status-line add` replaces a differing `cli-helper/milkmysub-status-line` without changing `settings.json`, and `status-line remove --yes` deletes that helper copy.
- [x] `mms activity`, `mms history` and `mms report` work on this computer without modifying real data or sending any prompt.
- [x] A copy installed with `cargo install --locked --path crates/cli --root` in a temporary folder runs `mms status`.

## Verification

Debian GNU/Linux 13 (trixie) x86_64 with Rust 1.101.0, fake CLI integration tests, `mms-check`, a temporary-root `cargo install --locked --path crates/cli` run of `mms status`, and live read-only `mms activity`, `mms history` and `mms report` runs against local data. No native macOS or Windows binary was tested here.
