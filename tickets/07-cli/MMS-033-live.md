# MMS-033 · Open `mms` as a running app

**Milestone** After the first release

**Requires** [MMS-032](MMS-032-claude-limits.md)

[Ticket index and shared requirements](../README.md)

## Outcome

Running `mms` with no subcommand in a terminal opens a live terminal app that keeps refreshing connected providers, runs the scheduler, reminder and queue loops in the background, and stays open cleanly over SSH or inside `tmux` without needing the desktop window.

## Implementation

1. Move `src-tauri/src/instance.rs` into `crates/storage/src/instance.rs` (keeping `File::try_lock`, `Drop` unlock, and its existing test), expose `Instance` from `mms-storage`, and add `Instance::acquire_quiet` so live `mms` shares `<cache_dir>/com.ankojh.milkmysub/instance.lock` with the desktop app without creating a `show-window` request file. One-shot commands take no lock.
2. Add `Catalog::clear_choice` in `crates/providers/src/catalog.rs` and shared runtime helpers in `crates/cli/src/app.rs` (`build_runtime`, `cache_dir`, `system_zone`, `read_paused`) so the live engine starts without installing the one-shot `exit(130)` signal handler.
3. Add `crates/cli/src/engine.rs` separated from the UI: acquires the quiet instance lock, starts `Refresher`, `Dispatcher`, `Reminders` (with a terminal notifier) and queue `Runner` (with unknown idle `None`, keeping `mms-cli` free of async runtimes), wakes all three loops on new readings, ticks `Refresher::tick(true)` and `Schedules::retry_disables()` every 5 s, syncs external store changes (`Setup` connections and CLI choices, pause preference, saved plans, reminder settings) every 2.5 s, publishes deduplicated plain `LiveData` snapshots to the UI channel, and shuts down in desktop order (`Runner`, `Dispatcher`, `Reminders`, `Catalog::shut_down`, `Dispatcher::settle`, release lock).
4. Add `crates/cli/src/live/{mod,text,ui}.rs` using `ratatui` and `crossterm` (no async runtime or desktop deps):
   - Sanitize terminal escape sequences, control characters and Unicode bidi overrides, and truncate/wrap by display width.
   - Header (`MilkMySub`, running/paused/store-unreadable state, local clock), tabs (**Overview**, **Schedule**, **Activity**), persistent reminder strip across tabs with one terminal bell per new notice from the UI thread, scrollable content, 1-line key footer, `?` help overlay, too-small screen guard, and `NO_COLOR` support.
   - Handle key presses only (`KeyEventKind::Press`) for `1`-`3`, `Tab`/`Shift+Tab`, arrows/`j`/`k`/`PgUp`/`PgDn`/`Home`/`End`, `r`, `p`, `d`, `?`, `q`, and `Ctrl+C`.
   - Catch `SIGINT`, `SIGTERM` and `SIGHUP` via `ctrlc`'s `termination` feature to set a stop flag, stopping the engine and restoring the terminal (including on panic) before exiting.
5. Update `crates/cli/src/main.rs` so `mms` with no subcommand opens the live app in a TTY, or prints help to stderr and exits with `2` when stdin or stdout is not a terminal.
6. Update `docs/user-guide.md` and `tickets/README.md`.

## Acceptance tests

- [x] With the lock taken, a second start is refused and leaves no request to show the window.
- [x] The Overview drawn at 80×24 from fixed data shows both limits, the reset and the pause state.
- [x] Real-data PTY run at 80×24 refreshes, switches all three tabs, toggles pause twice to preserve state, quits cleanly, restores the terminal, and leaves no provider processes behind.
- [x] Temp-home PTY runs with `mms-fake-cli` verify lock refusal, non-TTY exit 2, external change pickup, and clean shutdown on `SIGTERM` and `SIGHUP`.

## Verification

Debian GNU/Linux 13 (trixie) x86_64 with workspace unit and integration tests, full repository verification, dependency tree check (`cargo tree -p mms-cli` free of desktop/async crates), and PTY verification at 80×24 with both real sign-ins and `mms-fake-cli`. No native macOS or Windows binary was tested here.
