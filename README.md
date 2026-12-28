# MilkMySub

MilkMySub reads your existing CLI sign-ins and shows available plans, usage and reset times in Overview. In Schedule you plan and preview requests for each subscription. Activity shows what comes next and what happened to each planned request. The app can remind you to send the first message yourself. Automatic sending is unavailable. You can explore the app without a CLI or account.

The [user guide](docs/user-guide.md) explains installation, a quick start, updates and removal. [Build and publish a release](docs/releasing.md) is for maintainers.

## First launch

1. Open MilkMySub. Codex, Claude Code and OpenCode appear independently as each check finishes. You never need to give MilkMySub a password, token or model. OpenCode lists configured providers only. Claude Code limits require the optional [status line helper](docs/providers/claude-code.md#how-the-app-reads-it). Review the preview before changing Claude Code settings.
2. If a CLI is missing, **Get** opens its official instructions. If signed out, run the command shown in your terminal. Return to setup or Settings to recheck, or use **Check**. If the provider requests a pause, wait until the time shown.
3. To switch installations, expand **Choose which … to use**. Select a listed copy or use **Find** to open the system file picker. Check the resolved path before selecting **Use this one**. Only confirm paths you trust. If a chosen executable moves, repeat this step.
4. Choose **Go to Overview** or **Skip for now**. Both save setup completion. Checks already started can still finish. Return to **Settings** to add a newly installed CLI or **Disconnect** a provider. Disconnect stops refresh and keeps the CLI signed in and past samples intact. Remove the Claude helper separately in Settings if desired.

Tab and Shift+Tab move between controls. Enter activates the focused button. Each provider announces its own check status.

## Overview

Each bar shows the percentage used, with marks at 25, 50 and 75%. The remaining amount is above it. A label sums up a current reading: **Full udder** below 25% used, **Flowing** below 75%, **Last drops** from 75% and **Milked dry** when the limit is used up. An old reading has no label. Open **Details** for the source, the time of the reading and the local time zone. Check every limit in a billing pool. An exhausted weekly limit can still block included use after a short reset. Further use may draw on paid credits. The countdown asks for a refresh at expiry. Until new limits arrive, the old reading is marked pending. **Refresh** and **Retry** respect provider pauses. Claude Code needs a new status line observation. OpenCode does not report Go usage.

**While you wait** appears when a current reading shows that a limit is used up. It names each other connected provider that has confirmed capacity, with the reason, the time of the reading and the next reset. If none qualifies, it shows only the earliest confirmed reset.

- **Rules.** The [host](crates/dispatch/src/suggest.rs) uses the same [checks](crates/scheduler/src/decide.rs) as a scheduled start. The sign-in must be a subscription and the billing must exclude paid use. The identity must be confirmed. The short limit and each longer limit must be reported, current and above the reserve. The reserve comes from the schedule of the subscription. Without a schedule it is 10%.
- **Shared allowances.** A used up limit excludes every provider that uses the same allowance or account. An old reading of that limit excludes them until its reset.
- **Order.** The provider with the earliest reset comes first. Percentages of two plans are not compared, because they are not the same amount of work.
- **Expiry.** A suggestion goes away when its readings are too old (10 minutes, or 60 minutes for Claude Code) or at the next reset. A new reading can bring it back.
- **Privacy.** `suggestions` takes no input and returns provider names, times and the reserve. It runs no CLI, sends no prompt and gives no data to a provider. The link opens Settings in the app.

Today only Codex can qualify. Claude Code does not report whether use can cost extra money, and OpenCode does not report usage. For the same reason, a Codex plan with paid credits or without a reported short limit does not qualify.

**Manage account** opens Settings. **Hide** collapses a provider while checks continue. **Show** restores it. **Hide** in **While you wait** hides suggestions in the same way. The webview stores only a visibility flag per hidden provider, and one for suggestions, in local storage, separate from SQLite. These flags survive an app restart and a database reset.

## Desktop controls

Open **Settings → Desktop controls** or **Schedule** to pause or resume scheduling. Scheduling starts paused. Resume changes only the global pause. It never connects a provider, enables an account or makes automatic sending available. Read-only subscription checks continue. If a pause cannot be saved, it holds for this session. Fix storage and choose **Save pause again** before quitting.

The window opens maximized. Closing quits by default. On macOS and Windows, **Close to tray** lets closing hide the window when the tray is available. Hiding stops periodic Codex reads. Use **Open** in the menu bar or notification area, or launch MilkMySub again to recover the window. **Refresh** asks connected providers for an update and respects provider pauses. **Quit** stops timers, scheduling and running provider checks. Your CLI sign-ins are unchanged. Use the CLI to sign out.

Linux always keeps a normal window and quits on close. The optional tray needs an AppIndicator host and a runtime such as Ubuntu’s `libayatana-appindicator3-1`. A loaded library cannot establish that an icon is visible. Without an icon, use Settings for Pause, Resume and Quit, and Overview for Refresh.

**Start at login** is off by default. Check it to open the app at your next login. Uncheck it to remove the registration before moving or uninstalling the app. If the OS blocks startup, check Login Items on macOS, Startup apps on Windows or your desktop’s autostart settings on Linux. Registration uses only your account (`~/Library/LaunchAgents/MilkMySub.plist`, the Windows current-user Run value `MilkMySub`, or `~/.config/autostart/MilkMySub.desktop`). No service or administrator access is required.

The window uses `desktop_status`, `desktop_action`, `desktop-status` events and `quit`. It cannot supply an executable or registration path. Migration 005 adds the close choice to SQLite. Reset clears it and pauses scheduling. The separate OS login entry lasts until removed. An instance lock and temporary focus request in the user cache under `com.ankojh.milkmysub` work independently of SQLite. If the app cannot check for a running copy, it stops before opening SQLite. Restore cache permissions or free space and reopen. The status line helper runs independently.

## Develop

Install Node.js 24 with npm and stable Rust through rustup, including rustfmt and Clippy. The project targets these minimum OS versions. They are support targets, not a record of testing on every minimum version.

| OS | Native prerequisites and recovery |
| --- | --- |
| Ubuntu 24.04 LTS | Run `sudo apt update && sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev`. If GTK or WebKit is missing, check `pkg-config --modversion gtk+-3.0 webkit2gtk-4.1`. Use a graphical session to open the window. |
| macOS 13 | Run `xcode-select --install`. For SDK errors, check `xcode-select -p` and select an installed Xcode toolchain. |
| Windows 10 22H2 | Use the Rust MSVC toolchain. Install Visual Studio 2022 Build Tools with Desktop development with C++ and the Windows SDK for linker errors. Install or repair Microsoft Edge WebView2 Evergreen for a missing webview. Restart the terminal after setup. |

See the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for platform details.

From the repository root, populate both dependency caches while online.

```sh
npm ci
cargo fetch --locked
```

Start the desktop app with **`npm run dev`**. It can run offline after installation. Allow local loopback on 127.0.0.1 port 1420 and close any previous development server using that port. Use Tab and Enter to switch pages. If the footer cannot read the Rust version, refocus the window to retry or restart the app. `npm run dev` does not build the status line helper. Run `cargo build --workspace` once to try its setup.

## Command line

`mms` sets up providers and reads connected subscriptions from the terminal without opening a window, Tauri or WebKit. It shares the desktop app's data folder and can run while the desktop app is open. Reading sends no prompt and never asks for a password, token or API key.

```sh
cargo build --locked -p mms-cli
target/debug/mms providers
target/debug/mms connect
target/debug/mms status
target/debug/mms status codex --json
target/debug/mms schedule
target/debug/mms schedule preview codex --active-minutes 180
target/debug/mms suggest
```

- `mms providers [--json]` lists each provider, its connection state and discovered CLI installations (or the official install URL when missing).
- `mms connect [codex|claude|opencode]` checks existing CLI sign-ins and connects providers that return a reading. Without a provider name, it checks all three.
- `mms disconnect <provider>` stops MilkMySub from reading that provider while keeping the CLI signed in and past history intact.
- `mms use <provider> <path> [--yes]` chooses a specific CLI executable. For paths outside the known install folders, it prints the resolved path and asks for confirmation (or requires `--yes` without a terminal) before saving, and never runs an unconfirmed file.
- `mms status-line [add|remove] [--yes]` inspects, installs or removes the Claude Code status line helper after showing a preview of Claude Code's settings file and command. On `add`, `mms` copies itself into `cli-helper/milkmysub-status-line` inside the data folder so Claude Code can report limits without the desktop app; if a desktop app helper already runs for this data folder, `mms` leaves it unchanged.
- `mms status [codex|claude|opencode] [--json]` prints connected subscriptions, or the raw `Subscriptions` payload with `--json`.
- `mms schedule [show] [--message] [--json]` prints the global pause state, each subscription's saved schedule, reminder, next request, skipped day, why automatic sending is unavailable, and unplanned providers. Saved message text is omitted unless `--message` is passed; `--json` prints the serialized `View`.
- `mms schedule set <provider> [--allowance <id-start>] [options]` updates only the given schedule fields (`--start`, `--end`, `--zone`, `--days`, `--break`/`--no-breaks`, `--day-off`/`--no-days-off`, `--request HH:MM|auto`, `--active-minutes`, `--reserve`, `--message`, `--reminder on|off`) and saves a new revision. Automatic sending remains locked for every provider.
- `mms schedule preview <provider> [--allowance <id-start>] [options] [--learn] [--json]` previews the next workdays, calculated first reset, estimated waiting times, optional local history comparison (`--learn`) and dry-run check without saving.
- `mms schedule skip <provider>` and `mms schedule unskip <provider>` skip or restore the next planned request. `mms schedule off <provider>` or `mms schedule off --all` switches automatic sending off.
- `mms pause` and `mms resume` toggle the global scheduling pause without changing other preferences. Automatic sending remains unavailable after `resume`.
- `mms suggest [--json]` reports which connected provider is out of capacity, any other connected subscription with confirmed capacity above its reserve, and the earliest confirmed reset.

An open desktop app keeps its own connection list until it restarts, and keeps its own pause state until paused or resumed in the window.

## Run one prompt

`scripts/milk.sh` runs one prompt with the subscription of Codex, Claude Code or OpenCode Go. You start it yourself. The app does not use it, and it does not check what is left of your allowance.

```sh
scripts/milk.sh codex ~/Projects/app "Add a CSV export and test it"
scripts/milk.sh claude ~/Projects/app - --minutes 20 < task.md
scripts/milk.sh opencode ~/Data/sales "Join the files into all.csv" --model opencode-go/kimi-k3
```

It needs macOS or Linux and a CLI that is signed in. In a Git repository the work happens in a new worktree that starts from the last commit. Any other folder is changed directly. It stops after 40 minutes, or after `--minutes`. It ignores OpenAI and Anthropic API keys in your environment, because those cost extra. It cannot see whether paid credits, extra usage or Use balance are on, so switch them off with the provider first.

**Nobody approves commands while it runs.** Codex can write only in the working folder and in temporary folders. Claude Code decides with its auto mode. OpenCode has no sandbox here and approves everything that your settings do not deny.

## Verify

Run **`npm run verify`** for Rust formatting, TypeScript, Vite, UI tests, Clippy, Rust tests and a debug desktop build with embedded assets. This produces an executable under `target/debug` without bundling an installer. [GitHub Actions](https://github.com/ankojh/MilkMySub/actions/workflows/verify.yml) runs the same command for pull requests and pushes to main on Linux, macOS and Windows.

For headless work without desktop dependencies, run `cargo test --locked --workspace --exclude milkmysub`. Each library has its own Cargo test target. `cargo test --release` fails on purpose: the tests inject a permission that a release build must not contain.

- `crates/domain` holds pure domain logic without OS or Tauri dependencies.
- `crates/idle` reads how long nobody has used the computer.
- `crates/storage` owns SQLite migrations, settings, history and the attempt ledger.
- `crates/refresh` decides when a provider is read, and holds what is known.
- `crates/providers` holds the CLI adapters.
- `crates/scheduler` plans the first request of a workday and decides whether it may go out, without clock, storage or provider access.
- `crates/dispatch` runs those starts: it waits, checks again, claims the workday and records the result.
- `crates/cli` provides the headless `mms` binary over the library crates.
- `src-tauri` hosts the desktop window. `src` contains the React UI and typed bridge. `src/Cow.tsx` is the cow. `src-tauri/icons` has the same drawing as `icon.svg`, and only its head as `small.svg` for the tray and for icons up to 32 pixels. After a change to the drawing, export `icon.png`, `tray.png` and `icon.ico` again.

The desktop bridge exposes `app_version` and `storage_status`. Setup uses `setup_state`, `finish_setup` and `disconnect_provider`. The host lists programs with `provider_installations`, opens a native picker with `locate_installation` and accepts an installation ID through `choose_installation`. Only the host can use the dialog and notification plugins. `open_install_page` opens one of four fixed documentation addresses in the default browser. `subscriptions` returns what is known, `suggestions` returns what else the user can use during a wait, and `refresh_subscription` takes a provider name and reads that provider again. The event `subscriptions` carries the same payload after each change. The event `scheduler` reports the steps of a scheduled start or a queued task with codes, times and IDs only. The schedule page and Activity read their data again after it. [Activity, reminders and the report](#activity-reminders-and-the-report) use `activity`, `notices`, `dismiss_notice`, `reminder_choices`, `choose_reminders`, `try_notification`, `keep_history`, `clear_history`, `report` and `save_report`, and the event `reminders` without content. None of them runs a CLI. The [schedule screen](#schedule-screen) uses `schedules`, `time_zones`, `preview_schedule`, `save_schedule`, `enable_schedule`, `disable_schedule` and `skip_request`. They take the pool ID, the revision that was edited and the form, and none of them runs a CLI. `codex_account`, `claude_account` and `open_code_account` read the sign-in, and the plan and limits where the CLI reports them. `claude_status_line` returns a preview, and `change_claude_status_line` makes the previewed change to Claude Code’s user settings. It takes `add` or `remove` and the ID of the preview. None takes a path, CLI argument or command text. The main window may listen and unlisten for events, including the focus event. No shell, filesystem or HTTP plugins are installed. The production content security policy limits connections to Tauri IPC. Development adds the local Vite server and its reload socket. All assets ship locally.

Tested on Ubuntu 24.04.5 x64 with WebKitGTK 2.52.6, Rust and Cargo 1.100.1, Node 24.22.1, npm 11.19.1, Tauri and its CLI 2.13.1, React 19.3.1, TypeScript 5.9.3 and Vite 7.3.8. Tests use a [fake provider CLI](crates/providers/fixtures/fake_cli.rs).

## Subscription contracts (v1)

The [Rust domain](crates/domain/src/lib.rs) and [TypeScript schema](src/contracts.ts) share [synthetic snapshots](fixtures/snapshots-v1.json). Parse UI payloads with `snapshotV1.parse`. An unavailable field carries a reason. A known empty meter list means confirmed absence of limits. Plan names do not supply missing observations. Timestamps use RFC 3339 UTC with a trailing Z, durations use positive seconds and percentages range from 0 through 100.

Assign opaque local UUIDs. Reuse a billing account, workspace and allowance combination only for verified identifiers or an explicit link. Use a distinct local workspace for a personal account. Keep unresolved pools unconfirmed. Labels and installation IDs never establish a match. Keep model groups on separate meters.

A meter records its own source, observation time and freshness. Report an inactive window only with explicit evidence. Missing usage yields an unknown window, even with a reset. The inactivity check alone never authorizes a request. The adapter interface and fake clock are for testing without live CLIs. The Rust tests and the UI tests share the payloads of [`codex_account`](fixtures/codex-account-v1.json), [`claude_account`](fixtures/claude-account-v1.json), [`claude_status_line`](fixtures/claude-status-line-v1.json) and [`subscriptions`](fixtures/subscriptions-v1.json).

## Local storage

At startup the host opens `storage/usage.sqlite3` inside the Tauri application data directory for `com.ankojh.milkmysub`. SQLite ships with the app. On Unix the storage directory is mode 0700 and the file is 0600. Windows inherits the user's application data permissions. Data is local and unencrypted. Migration 004 stores setup completion, provider connection decisions and explicitly selected CLI paths, including confirmed targets. Full reset clears these choices. Keep secrets out of user-defined messages.

The [storage API](crates/storage/src/lib.rs) keeps normalized observations for 30 days by default. Set retention to zero to stop recording samples. Each cleanup, on launch and after each saved reading, removes at most 500 expired samples. A sample that is read again is stored once. Clearing history keeps settings, queued tasks and duplicate protection. Full reset first pauses scheduling, then removes settings, samples, messages, queued tasks with their data and the attempt ledger. Settings offers the retention and clearing the history. Full reset is a backend operation. The webview has no database access.

Migration 009 adds the plan name and the type of pool identity to each new observation. Old observations have no such information. The app keeps them for the usual period but does not use them to estimate work time.

Migration 010 adds the switch and limits of the [task queue](#task-queue), its tasks, the selected data and a place for results. These tables are apart from the usage logs. An upgrade starts with an empty queue that is off.

Migration 011 adds the runs of tasks to the attempt ledger, with the reset of the period that each one used. It also adds the outcome of a task and the number of days to keep a result. The upgrade ends every earlier approval, because the app then said that it runs no task. The tasks and their data stay, and the user must approve each task again.

A schedule saves local clock minutes and its time zone. The [ledger](crates/storage/src/ledger.rs) records UTC slots and transitions separately from the intended local date. Only a new claim followed by a committed dispatching transition can proceed to execution. On uncertain delivery, preserve the attempt and avoid retrying. Migration 006 adds the reset that confirmed a start, kept apart from the provider's answer. At launch, claims that were never sent are closed, and an interrupted send becomes uncertain. Never delete a ledger to resolve a lock. Migration 007 adds breaks, days off, the first request, the user's estimate, the reserve, the reminder, a skipped day and the confirmed revision. A schedule from before it is incomplete and starts nothing until it is saved again. Migration 008 adds the reminders that were claimed, the last reason why a start was blocked for each workday, quiet hours and the choice of details in notifications. Nothing that decides to send reads them.

If the app reports that automatic requests are blocked, follow the step it shows: close other instances, free disk space, or check application data permissions, then reopen the app. A database from a newer release requires updating the app. Migrations roll back on failure. With an unavailable ledger the app still opens, blocks every automatic request, and shows the reason and recovery step above each page. It never replaces or deletes the database. A failed launch cleanup is retried at the next launch.

## Refreshing

The [refresh service](crates/refresh/src/lib.rs) is the only place that reads a provider, for the window and for the scheduler. Setup and Settings check each provider unless disconnected. A successful reading connects it for future launches. With unavailable storage, checks require an explicit request.

- **When.** Connected providers refresh on launch and wake. Only Codex also refreshes every five minutes while the window is visible. Setup and Settings recheck immediately when the window regains focus, including after an account switch. They skip disconnected providers and checks already in progress. Provider pauses still apply.
- **How often.** Requests for a provider that is being read share that reading. At most two background readings run at once, and a slow one never delays another provider. A reading right before a start does not queue behind them. After failures the wait doubles from five minutes up to an hour. If a provider says when to ask again, nothing asks earlier, not even the user, until the app closes. The next launch does not remember it.
- **What is shown.** The last good result stays, with its own observation times, and each limit is marked stale with a reason after a failure, its reset, or ten minutes (an hour for Claude Code). A result replaces the older one as a whole, so a missing field stays missing. It is published only after it is saved. A result from before a sign-out, an account change or a newer check is dropped. If a result names no account, a different label or plan also counts as an account change.
- **Identity.** Limits belong to a subscription only through the provider's own identifiers or a link by the user. Until then nothing automatic can use them, and known subscriptions that could be the same are listed. A link never moves samples, and it always removes the schedule of the linked subscription, so the user has to agree again. No screen offers links yet.

Before a start the scheduler asks for a stricter reading. It always reads the provider again and refuses limits that are missing or older than it allows. That shows only that the limits are recent. Whether the start may go out is for the [send decision](#send-decision).

## Schedule planner

The [planner](crates/scheduler/src/lib.rs) suggests when to send the first request of a workday. The [scheduler loop](#scheduler-loop) and the [schedule screen](#schedule-screen) use it. A plan is never permission to send. That is a [separate decision](#send-decision) right before a start.

- **What it needs.** One short limit whose window starts with the first request, and its length, both as reported by the provider. For weekly-only plans, unknown rules or unknown lengths it returns a reason and never assumes five hours. How long an allowance lasts at work is the user's own estimate, never a reading.
- **What it compares.** The day without an early request, and early starts in 15-minute steps shorter than one window. It takes the one with the least waiting, the latest on a tie, and none if nothing improves. A manual time works without an estimate and then predicts no waiting.
- **What it respects.** It suggests nothing before a reported reset, or while a window from the previous shift could still run. Observed and predicted resets have different types. Each plan lists its assumptions, such as no other use before work.
- **Time.** A shift belongs to the local date on which it starts. A local time that the clock skips moves to the next minute that exists, and a repeated one means the first. The plan lists both. Zone rules come from the IANA data bundled through `jiff-tzdb`, the same on every OS. Update that dependency to get new rules.

The tests compare 4,000 generated days with a separate minute-by-minute simulation. The seed is fixed, so a failure repeats.

## Send decision

**Automatic sending is locked for every provider.** [permission.rs](crates/domain/src/permission.rs) holds one reviewed constant per provider, and all three say "not cleared". No setting, environment variable, file or database value changes it. Turning one on is a code change and a release. It is checked in the decision and again directly before a CLI is started to send. One test fails if a provider is cleared, and another checks that the decision never allows anything with these constants.

[`decide`](crates/scheduler/src/decide.rs) is a pure function for preview and execution alike. The [scheduler loop](#scheduler-loop) calls it. The [start for Codex](docs/providers/codex.md#how-a-start-would-work) is built behind the same lock, and checks the permission and the evidence again itself. The decision answers Allow until a time, Recheck from a time, or Skip, with every reason it found. The permission is reported apart from the technical reasons, so it stays visible what else is missing. Each reason has a short text, a next step and a kind: temporary, changeable by the user or a reset, a limitation, or over for this start.

- **Unknown blocks.** Zero percent used, a reset in the past or a plan name do not show that no window runs. Only the provider's own word in a reading less than 60 seconds old does. Otherwise the user can set a reminder and check by hand. The 60 seconds are a starting default and also apply to limits that arrive only while the provider's program is used.
- **Every limit counts.** That includes limits of the whole account that come with another allowance. A limit that the provider does not mention is unknown. Its check is dropped only if the provider says that it does not exist. A limit for some models, or without a known scope, never stands in for a missing general one.
- **The reserve** blocks when usage is exactly at it. The provider's number is used as it is. If the provider rounds down, a start can leave up to one point less than the reserve, so rounding can err towards sending. The reserve is part of each schedule.
- **No cost ceiling.** A percentage alone cannot guarantee a maximum cost. A provider may report late, round, or bill what comes after a limit. So any billing other than a plain subscription blocks, whatever the percentage.
- **One start per allowance and workday.** An attempt with an unknown outcome counts as sent. A ledger that cannot be read blocks.
- **A pause** counts from the running app as well as from the database, because a pause that could not be saved is known only to the app.

The tests use synthetic readings and a fake provider that counts requests: one for an allowed start and none for anything else.

## Schedule screen

The [schedule service](crates/dispatch/src/schedules.rs) is behind the Schedule page. The window only passes on what was typed and formats what comes back. All rules, time zones and clock changes are in Rust, and the preview uses the same plan and the same decision as the loop.

- **One schedule for each allowance.** All CLIs that use it are listed. A subscription that is not seen right now keeps its schedule. A CLI without an account ID, such as OpenCode, can have neither a schedule nor a reminder.
- **Revisions.** One transaction saves everything as one new revision. An edit that began from an older revision is refused.
- **Confirmation.** Automatic sending needs the user's agreement to one revision and its first request. Every change except the reminder takes it back. The host refuses it while the provider is locked, so a schedule that is saved now does not start sending in a later release. It does not end a pause.
- **Switching off** holds at once. If it cannot be saved, the screen says so and the app keeps trying. It also works when the schedules cannot be read.
- **Skip next request** is for one workday. Undo takes it back.
- **Preview and dry run** use the last reading, say how old it is, and start no process and no reading.
- **Local estimates** are off by default. Only `preview_schedule` with `learn: true` compares history. It reads samples for this installation, account, workspace, allowance, plan and model group within the retention period. It uses the schedule's time zone, hours, breaks and days off. It does not save the result or change permissions.
- **Reminders** are chosen here for each schedule. They need no confirmation, see [below](#activity-reminders-and-the-report).

The [estimate](crates/scheduler/src/estimates.rs) uses the first complete session on each earlier workday. The first reading must show at most 5% used within six minutes of the start of a first-use period. The last must show exhaustion and at least 100% used. The app needs at least three intervals. Each must last at most six minutes and show an increase of more than one percentage point. It rejects sessions with stale readings, a reset, a break or a request from the app. It counts no time before the first reading.

After five such workdays, the planner uses the median time to the limit. It compares the new start with the start in the current preview, or with no early request. It uses the same work rate for both. It shows a suggestion only if the median gives less waiting. It repeats the comparison at the observed rates to show the range of savings.

The window's tests use `fixtures/schedules-v1.json`, which a test in `crates/dispatch` compares with the real views. Set `MMS_WRITE_FIXTURE` for that test to write the file after a change.

## Task queue

The [queue](crates/dispatch/src/queue.rs) is optional and off by default. It shows what each read-only task sends and what blocks it. The [runner](crates/dispatch/src/run.rs) can run one approved task in a usage period that is active. **It is locked for every provider, so this version runs no task and sends no request.**

- **Consent.** The queue has its own switch in Settings. A schedule or the pause cannot switch it on. The user also approves each task. The approval is a SHA-256 digest of the exact text, the provider, the account, the kind of task and the time limit. The host compares it each time.
- **End of consent.** These changes end an approval: another file, an edited task, another account in that CLI, a disconnect, another CLI installation, a new link, **Cancel task**, switching the queue off, or the upgrade with migration 011. If the first account returns, the user must approve again. A new order, a pause or new limits do not end it.
- **Input.** The host opens the native file dialog. The window cannot send a path. The host reads only the selected file and keeps a copy, so a later change on disk is not sent. The limit is 64 KB of UTF-8 text for each task and 20 tasks.
- **Filter.** The host [refuses](crates/dispatch/src/input.rs) a file with a known type of credential and replaces private paths with `[private path]`. It cannot find everything. An unquoted path with a space is replaced only up to the space. The user must read the exact text before the approval.
- **Check.** [`judge`](crates/scheduler/src/queue.rs) returns every reason that blocks a task. The view, the check before a run and the check during a run all use it. The first task in the list that nothing blocks is next. It reads the limits with the same rules as the [send decision](#send-decision). A used up limit in another CLI with the same allowance also blocks.
- **Limits.** Less than 45 minutes to the reset, more than 40% left of the short limit, at least 20 minutes since the last use of the computer, and more than 30% left of each longer limit. The user can change them. Exactly 45 minutes, 40% or 30% blocks. Exactly 20 minutes is enough. The reserve of a schedule also applies.
- **Period.** A task needs a period that runs now. The queue never starts one. The time limit and five more minutes must fit before the reset.
- **Order.** The order of the list is the priority.

### What keeps tasks locked

Three conditions block every task in this version. Each one is sufficient.

1. `Permission::of` clears no provider for automatic requests. See [Send decision](#send-decision).
2. `JobPermission::of` in [permission.rs](crates/domain/src/permission.rs) clears no provider for tasks. If a release clears one provider for starts, its tasks stay locked.
3. `job_bound` in [compatibility.rs](crates/providers/src/compatibility.rs) is false for each CLI. No CLI has a documented option that limits the subscription use of one task. The [provider report](docs/providers/README.md#queued-tasks) gives the sources.

The process runner checks both permissions again before it starts a CLI. While a lock applies, the runner waits without a timer. It reads no idle time and no provider, and it claims nothing.

### How a task runs

- **Idle time.** [`mms-idle`](crates/idle/src/lib.rs) gets only the time since the last input. It gets no keys, pointer positions, windows or screen content, and it needs no permission from the user. macOS uses Core Graphics and Windows uses `GetLastInputInfo`. Linux uses the idle monitor of GNOME on D-Bus. Other Linux desktops give no answer, and an unknown time blocks the task.
- **Before a run.** The app checks everything, reads the provider again, and then checks everything again with that reading. Then it claims the period in the ledger. It checks again, compares the approval with the text, and saves "dispatching" before it starts the CLI. If a save fails, nothing is sent.
- **One in each period.** The ledger keeps the reset of the period with each run. A second task cannot use the same period, also if the first one failed. Two resets less than one hour apart count as the same period.
- **Priority.** Tasks and scheduled starts share one lock for each allowance. A task does not run if a scheduled start would come before its end. If a start becomes due during a task, the task stops and the start waits for that.
- **The request.** The CLI gets the approved text on stdin. It runs in an empty temporary folder, with the isolation and the disabled tools of a [locked start](docs/providers/codex.md#how-a-start-would-work). If the output of Codex shows a command, a file change or a tool, the app keeps no result.
- **Stop.** The app checks four times each second while the CLI runs. It ends the CLI when the user returns, or when idle time is not known any more. A pause, the deadline, a switched off queue, a removed approval, another account, a disconnect, a reached reserve and quitting also end it. The request can be out already, so the outcome is uncertain. The app cannot give back allowance that was used.
- **Never twice.** From the save of "dispatching", the task has an outcome in SQLite. No later step takes that away. After a crash or a restart of the computer, the outcome is uncertain. If the app closed after the claim but before that save, nothing was sent, and the task is over too. To send the same text again, the user must add and approve a new task.
- **Result.** The app keeps at most 64 KB of text, without control characters. The window gets it only with `read_queue_result` and shows it as plain text. The app deletes it after seven days. The user can set 1 to 90 days or delete it earlier. Each cleanup, on launch and after each saved reading, applies the limit.

[Activity](#activity-reminders-and-the-report) shows the kind of the task and its outcome. The data and the result of a task are not in the report, in Activity, in events or in the usage logs. **Remove task and data** deletes both. The window's tests use `fixtures/queue-v1.json`, written in the same way as the schedule views.

The [tests](crates/dispatch/tests/dispatch/run.rs) use fake CLIs, a fake clock, a fake idle time and permissions that only tests can have. Others use the shipped permissions with an approved task and check that no CLI starts.

## Activity, reminders and the report

[Activity](crates/dispatch/src/activity.rs) reads the attempt ledger and changes nothing. Filters and the limit are applied in Rust. Times are in the zone of the schedule at that time. "Accepted" becomes "Accepted, reset observed" only after a later reading showed the reset. An uncertain request counts as sent and has no retry. A start that was blocked before its claim is listed with its last reason, one for each workday.

[Reminders](crates/dispatch/src/remind.rs) have their own thread, apart from the loop that sends. They also work while sending is locked, switched off or paused. They start no CLI and claim no request.

- **Four kinds:** time for the first message, a limit that resets soon during work, an expired sign-in, and a planned request that did not start. The time comes from the same plan as the preview.
- **Never twice.** Each kind is claimed in SQLite, at most once for each allowance and workday, before it is shown. A crash in between loses it. After sleep, one that no longer helps is dropped.
- **Quiet hours** use the zone of each schedule. A reminder is held to their end only if it still helps then.
- **Private.** A notification names no account, plan, path or message. The CLI and the time need their own choice.
- **In the app too.** Every reminder also appears above each page until it is dismissed, of no use, or the app quits. The notification plugin cannot tell on desktop whether notifications are allowed, so the app says that it does not know. On Linux it recognizes a missing notification service.

The [report](crates/dispatch/src/report.rs) is built from a fixed list of fields. The host saves exactly the text that the window showed, only to a file that the user picks, and sends it nowhere.

The window's tests use `fixtures/activity-v1.json` and `fixtures/reminders-v1.json`, written in the same way as the schedule views.

## Scheduler loop

The [loop](crates/dispatch/src/lib.rs) runs in the desktop app and starts nothing today. Without permission it stops before the claim, so there is no extra reading, no CLI and no ledger entry. Its plans are the complete schedules that the user confirmed, and none can be confirmed while sending is locked.

- **When it wakes.** At the next start, after a change of settings, pause, sign-in or limits, and at least every 30 seconds to notice sleep, a changed clock or another time zone. When paused, the loop waits without a timer after recovery and after workers and pending retries finish. Resume wakes it to check the time and plans again. A failed recovery or an unknown pause state keeps the timed retry.
- **Order.** Decide on what is known, claim the workday in the ledger, read the provider again, decide again, save "dispatching", ask for a pause once more, then send. If that save fails, nothing is sent. No database transaction is open while a CLI runs.
- **Late starts.** A start may go out up to ten minutes late, and never after work begins. It is checked again in full. An older day is never caught up. After a restart beyond the ten minutes, a new plan may still choose a later time on the same day.
- **Retries.** Only a reading that failed before anything was sent is tried again, after 5 seconds and then up to every minute, until the start is too late. A send is never repeated, whatever its result.
- **Restart.** The second instance of the app never gets this far. Even two loops on one database send once, because the claim belongs to the shared allowance and the workday. If the app ends during the reading, that workday's start is skipped.
- **While a CLI runs.** A pause, a disconnect, a changed schedule and quitting all end the CLI. They cannot take back a request that is already out, so its result is then uncertain and counts as sent.
- **Confirmation.** An accepted request and a confirmed new window are separate facts. The second comes only from a later reading, never from another request.

The tests use a fake clock and fake CLIs. One runs the app's own loop with a due start and the shipped permissions, and checks that no CLI starts.

## Provider CLIs

The [providers crate](crates/providers/src/lib.rs) finds `codex`, `claude` and `opencode` in PATH and in known install folders, so a desktop session with a short PATH still finds them. It never reads shell startup files. Known folders are listed in [search.rs](crates/providers/src/search.rs).

- A CLI in the current folder, a project folder or a place anyone can write to never runs, even when chosen explicitly. Any other CLI outside the known folders runs only after the user confirms its resolved path.
- No shell is involved. Links are resolved. A shim of mise, Volta or snap links to the manager itself, so it is refused. CLIs installed with npm under a Node version of mise are found directly. On Windows, npm and pnpm `.cmd` wrappers are read as text and replaced by the program and script they name. A wrapper that differs from the known forms is refused.
- Only `--version` runs during discovery, with a deadline. The version is remembered until the file changes. If a chosen CLI disappears, the app reports it and does not switch to another one.
- Each run gets an empty working folder, a short list of environment variables without API keys, an output limit and a deadline. Timeout, cancellation and exit end the whole process tree through a process group on Unix and a job object on Windows. On Unix, a descendant that starts its own session can escape.
- Diagnostics hold only provider, operation, outcome, elapsed time and version. Raw output stays in memory.

Windows has no check for folders that anyone can write to. The known folders and confirmation still apply there.

Reading Codex starts `codex app-server`. Reading never starts a thread, a turn or a sign-in. [How it works](docs/providers/codex.md#how-the-app-reads-it).

Reading Claude Code runs `claude auth status --json`. Limits come from `milkmysub-status-line`, a small program next to the app that Claude Code runs with its status line once the user has confirmed a preview. It keeps two limits in `status-line` inside the application data directory and drops the rest of its input. [How it works, and how to remove it](docs/providers/claude-code.md#how-the-app-reads-it).

Reading OpenCode runs `opencode auth list`, from version 2 as JSON. It shows the names of saved providers and nothing about a subscription, because OpenCode reports nothing about one. [How it works](docs/providers/opencode-go.md#how-the-app-reads-it).

Real CLIs were run only signed out, for the [compatibility report](docs/providers/README.md). It records what each tested version can report. No provider is cleared for automatic starts, and the function that starts a CLI [refuses to send](#send-decision) with one that is not.

The [release verification record](docs/release-verification.md) lists the three-OS evidence, open workflow tests and manual release checks.
