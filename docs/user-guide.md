# MilkMySub user guide

MilkMySub shows the limits of your AI subscriptions and previews a schedule around your work hours. Choose the terminal app or the desktop app. Both use the same local data.

## Install

For the standalone terminal app, follow [Install `mms`](#install-mms). Prebuilt binaries need no compiler or Node.js.

### Desktop app

If no desktop release is available, follow the [build instructions](../README.md#develop) and run `npm run package` for a local install. The following instructions apply to published desktop packages only.

Get the desktop package for your computer from the project's [releases page](https://github.com/ankojh/MilkMySub/releases). Do not use a file with `unsigned` in its name. Such a file is an internal test build.

| Computer | Package | Minimum system |
| --- | --- | --- |
| Mac with Apple silicon | `aarch64.dmg` | macOS 13 |
| Mac with Intel | `x64.dmg` | macOS 13 |
| Windows, x64 | `x64-setup.exe` | Windows 10 22H2. The installer gets Microsoft Edge WebView2 if it is missing. This step needs the internet. |
| Ubuntu or Debian, x64 | `amd64.deb` | Ubuntu 24.04. The package manager installs WebKitGTK 4.1. |
| Other Linux, x64 | `amd64.AppImage` | glibc 2.39 or later. Some systems also need FUSE 2. |

These are support targets. The [verification record](release-verification.md) lists what was tested.

1. Compare the checksum of the file with its line in `SHA256SUMS`. Use `shasum -a 256 FILE` on macOS, `Get-FileHash FILE` on Windows or `sha256sum FILE` on Linux. The Linux packages have no signature.
2. Install the app.
   - **macOS:** Open the DMG. Move MilkMySub to Applications before you open it.
   - **Windows:** Run the installer. It installs for your account only and needs no administrator.
   - **Debian package:** Run `sudo apt install ./FILE.deb`.
   - **AppImage:** Put the file in a permanent folder and name it `MilkMySub.AppImage`. Run `chmod +x MilkMySub.AppImage`. Then open it.

On Linux, the tray icon is optional. It needs an AppIndicator host and `libayatana-appindicator3-1`. The app always keeps a normal window.

## Quick start

1. Install at least one provider CLI and sign in with it. MilkMySub uses this sign-in. It never asks for a password or token.

   | CLI | Instructions | Tested version | What the app can show |
   | --- | --- | --- | --- |
   | Codex | [Install Codex](https://learn.chatgpt.com/docs/codex/cli) | 0.180.0 | Account, plan, limits and reset times |
   | Claude Code | [Install Claude Code](https://code.claude.com/docs/en/setup) | 2.1.358 | Sign-in, 5-hour and weekly limits and reset times (from 2.1.358; optional status line fallback in the desktop app). |
   | OpenCode | [Install OpenCode](https://opencode.ai/docs/) | 1.19.6 | Names of saved providers. It reports no Go plan or usage. |

   These versions were tested signed out on Ubuntu. The app also tries other versions. See the [compatibility report](providers/README.md).
2. Open MilkMySub. Setup checks each CLI. Use **Check** after you install a CLI or sign in.
3. Open **Overview**. Look at every limit. A weekly limit can stop your work even after the short limit resets.

   ![Overview with a simulated Codex account, 25% of the 5-hour limit used and 60% of the weekly limit used](images/overview.png)

   *Example 1, with simulated data.*
4. Open **Schedule**. Enter your work hours, breaks and message. The preview compares a day with an early first request and a day without one. A preview sends nothing.

   ![Schedule with a simulated first request at 06:45, automatic sending locked and about one hour less waiting](images/schedule.png)

   *Example 2, with simulated data. It is separate from example 1.*
5. Choose **Enable automatic sending** and confirm the message and first request. Resume scheduling. For manual sending, leave the schedule off and select a reminder under **Edit schedule**.

## Use another subscription while you wait

When a limit is used up, **Overview** shows **While you wait**. It names another connected subscription if its capacity is confirmed. It shows the reason, the time of the reading and the next reset. To check the provider, select its **setup in Settings** link. The app sends nothing and gives no information about your work to the provider.

The app does not suggest a provider if:

- one of its limits is used up or has reached your reserve
- it shares the used up allowance
- its reading is old, or a limit is not reported
- its use can cost extra money, or the CLI does not report this.

If no provider qualifies, the app shows the earliest confirmed reset. At this time, only Codex reports enough information for a suggestion. Plans have different sizes, so a percentage does not tell you how much work you can do.

To hide the suggestions, select **Hide**. The app keeps this choice. To see them again, select **Show**.

## Estimate work time from history

In **Schedule**, select **Compare with local history for this edit**. The app uses only readings on this computer. It sends nothing.

The app needs five workdays with frequent readings from the start of a short period until the limit is reached. Some CLIs do not report this information. If the plan or account changes, or if there are too few readings, enter your own estimate.

The app shows the number of sessions, the dates and the shortest and longest times. It uses the middle value (the median) to look for a start time that reduces your wait. The range shows how much the result can change with your use.

To keep your estimate, clear the checkbox. To copy the suggested minutes to the form, select **Use**. Check the new preview before you select **Save schedule**. Select **Cancel** to discard the edit. The comparison is off the next time you edit the schedule.

To delete the readings, go to **Settings** → **History** → **Clear history**. This removes the evidence for the next comparison. It does not change a value that you saved.

## Use the task queue

The task queue is optional. It is for short, read-only tasks that use allowance before a reset. In this version, the app is not cleared to run tasks with any provider. You can prepare tasks and see what blocks them. The app runs no task and sends nothing.

1. Go to **Settings** → **Task queue** and select **Set up the task queue…**. Read the text and switch on the queue. This consent is separate from your schedules.
2. Go to **Schedule** → **Task queue** and select **Add a task…**. Choose the task, the subscription and the time limit.
3. Select one text file of at most 64 KB. The app reads only that file and keeps a copy on this computer.
4. Select **Read and approve…**. Read all the text. Then select **Approve this task**.

The app refuses a file if it finds a password, key or token. It replaces private paths. It can miss some, so always read the text.

A task uses your allowance. It also uses your weekly or monthly allowance, even if the short limit resets soon. To change when a task may run, edit the limits in **Settings**.

The app keeps a copy of the file. Changes to the original have no effect. The approval ends if you replace the saved copy or edit the subscription or task. It also ends if you use another account or CLI installation, disconnect the CLI or switch off the queue.

For each task, the app shows every reason why it cannot run now. In this version, some reasons always apply. The app cannot run queued tasks, and no CLI has a confirmed limit for one task.

To change the order, select **Move up** or **Move down**. The first task has the highest priority. To delete a task and the copy of its file, select **Remove task and data**. **Clear history** does not delete them.

If a later version is cleared for a provider, tasks run in this way:

- The app runs at most one approved task in each usage period. It never starts a period for a task.
- It runs a task only while you are away from the computer. For this, it reads the time since your last input. It does not read keys, windows or the screen. On Linux, this works only with GNOME.
- It stops the task when you come back, or when you select **Stop task**. A stopped task can have used allowance. The app cannot give that back.
- It never runs a task again. Add the task again if you still need it.
- To read the answer, select **Show result**. A model wrote this text, so check it before you use it. The app deletes the result after seven days. To change this, go to **Settings** → **Task queue**.

## Use the command line

`mms` runs as a live terminal app or as one-shot commands without opening the desktop window. Building from source needs Rust, Cargo, and a C toolchain. It does not need Node.js or WebKit.

### Open `mms` as a running app

Run `mms` with no subcommand in a terminal:

```sh
mms
```

On first start, `mms` checks all three provider CLIs and connects those that answer. Press `g` for **Overview**. Later starts go straight to Overview. A disconnected provider stays off until you ask to reconnect it.

While `mms` is open, it refreshes connected providers and updates readings and countdowns. Scheduling and reminders run only while `mms` or the desktop app is open. Saving a schedule leaves sending off until you approve it.

Use `1`–`5`, `Tab` or `Shift+Tab` to switch tabs. The bottom line shows the keys for the current selection.

- **1 Overview** shows limits, resets and the next request. Press `r` to refresh, `p` to pause or resume scheduling, and `d` to dismiss the reminder shown at the top. Use `Left` and `Right` to choose a reminder when several are open.
- **2 Schedule** lets you select a subscription with the arrow keys. Press `Enter` to create or edit its schedule. Use `Up` and `Down` to move between fields. Page through the preview with `PgUp` and `PgDn`. Choose **Save schedule** or press `Ctrl+S`. If another session changed the schedule, your draft stays open until you choose to load the saved version or discard your changes. On the schedule list, press `a` to review the message, account and first request, then `y` to enable sending or `Esc` to cancel. Press `p` if scheduling is paused. Use `s` to skip or restore the next request and `o` to switch off automatic sending.
- **3 Activity** filters recorded requests by provider, outcome and dates. Press `f` to filter, `c` to clear the filter or `m` to show more.
- **4 Settings** lets you check and connect a provider with `c`, disconnect with `x` or choose its CLI with `u`. Confirm a file outside known folders only if you recognize the resolved path. Move down and press `Enter` to change or test reminders, manage history, or view and save a diagnostics report. Shortening retention, clearing history and overwriting a report all ask first.
- **5 Queue** shows tasks in priority order. Press `t` to read the terms and switch on the queue, `l` to change its limits, and `n` to add a task. **No provider can run tasks in this version.** Select a task with `Up` or `Down` and use `PgDn` to read every reason it cannot run.

#### Review and manage tasks

1. Choose the kind of task and subscription with the arrow keys. Set the time limit and press `Enter`. Type or paste a path to one UTF-8 text file. Press `Enter` to save a local copy. Changes to the original are ignored. Use `f` (**Replace file**) to update the copy.
2. Press `Enter` on the task and read the prepared text. Check for private data the app may have missed. A warning tells you when hidden characters and backslashes are shown as escapes. Use `PgDn` to reach the end. Resizing restarts the review.
3. Only then does `a` (**Approve this task**) appear. Approval covers the text, task, subscription and time limit identified by the digest on screen. If they change before approval, `mms` refuses and shows the updated text from the start. Press `Esc` to go back without approving.

Press `e` to edit, `K` or `J` to move up or down, and `Space` to pause or resume. Editing, replacing the copy, stopping with `x` or switching off the queue ends approval. Press `v` to read a saved result or `X` to delete it. Press `D` to remove the task, saved copy and result. Stopping and deleting ask first. The original file stays in place.

#### Navigation and reminders

Press `Esc` to go back. In a text field, letters are text and pasted line breaks are removed. Outside forms, press `?` for help or `q` to quit. `Ctrl+C` quits from any screen.

Reminders appear on every tab until dismissed and ring the terminal bell once per new notice. Set `NO_COLOR=1` to run without color.

To keep `mms` running on a remote machine after you disconnect from SSH, open it inside `tmux`:

```sh
tmux new -s mms mms
```

Detach with `Ctrl+B` then `D`, and return later with `tmux attach -t mms`.

Running `mms` with no subcommand outside a terminal (for example in a pipe or cron job) prints help to stderr and exits with `2`.

### Install `mms`

#### Prebuilt downloads

On [GitHub Releases](https://github.com/ankojh/MilkMySub/releases), open a **MilkMySub CLI** release tagged `cli-v…`. If none is available, [build with Cargo](#build-with-cargo). Download your file and `SHA256SUMS` from the same release into an empty directory. Open a terminal there.

| Computer | File | Verify in Terminal or PowerShell |
| --- | --- | --- |
| Apple silicon Mac | `mms-macos-arm64` | `shasum -a 256 mms-macos-arm64` |
| Intel Mac | `mms-macos-x64` | `shasum -a 256 mms-macos-x64` |
| Linux x64 (Ubuntu 24.04) | `mms-linux-x64` | `sha256sum mms-linux-x64` |
| Windows x64 | `mms-windows-x64.exe` | `Get-FileHash .\mms-windows-x64.exe -Algorithm SHA256` |

Check **About This Mac** for your processor. Compare the hash with the matching filename in `SHA256SUMS`, ignoring letter case. **Stop if the entry is missing or differs.** This checks the file against the release, but cannot authenticate the publisher.

Mac binaries use ad hoc signatures. They have no Apple Developer ID or notarization. Windows and Linux files are unsigned. If your system blocks the download, leave its protections enabled and use the source instructions below.

**macOS and Linux**

Set `file` to the exact name from the table. This example uses Apple silicon.

```sh
file=mms-macos-arm64
mkdir -p "$HOME/.local/bin" &&
  chmod +x "$file" &&
  mv -i "$file" "$HOME/.local/bin/mms"
export PATH="$HOME/.local/bin:$PATH"
mms --version
```

Add the `export` line to your shell profile if that directory isn't already on your PATH. On Linux, use Cargo if your system has an older glibc than the binary requires.

**Windows PowerShell**

```powershell
$bin = Join-Path $HOME "bin"
New-Item -ItemType Directory -Force -Path $bin | Out-Null
Move-Item .\mms-windows-x64.exe "$bin\mms.exe"
$env:Path = "$bin;$env:Path"
mms --version
```

Add the bin directory to your user Path for new terminals. Run `mms` to open the live app.

#### Build with Cargo

Install stable Rust, Cargo, and a native C toolchain (Xcode Command Line Tools on macOS). From any folder, run

```sh
cargo install --locked --git https://github.com/ankojh/MilkMySub.git mms-cli
```

This compiles the default branch locally. From an existing checkout, use `cargo install --locked --path crates/cli`. Cargo puts `mms` in its bin folder (usually `~/.cargo/bin`).

### First setup

1. Install at least one provider CLI and sign in with it. `mms` uses that sign-in and never asks for a password or token.
2. Run `mms` and check the results on the setup screen. Press `g` to continue, then `4` for **Settings** if you need to change a connection.

### One-shot commands

For one-shot setup, run `mms providers` to list installations and `mms connect` to connect all providers that answer. To connect only one, name it with `mms connect codex`. Run `mms status` for a snapshot. Claude Code 2.1.358 or later reports its 5-hour and weekly limits directly without changing Claude Code's settings.

| Command | Example | What it does |
| --- | --- | --- |
| `providers` | `mms providers` | Lists providers, connection state and installed CLIs. |
| `connect` | `mms connect codex` | Checks one provider (or all three) and connects those that answer. |
| `disconnect` | `mms disconnect codex` | Stops MilkMySub from reading the provider. The CLI stays signed in and history stays. |
| `use` | `mms use codex /path/to/codex --yes` | Picks a specific CLI executable. Paths outside known install folders ask first (or need `--yes`). |
| `status` | `mms status` | Reads connected providers and prints plans, usage and reset times. Name a provider to read only that one. |
| `schedule` | `mms schedule` | Shows the pause state, saved schedules, next possible requests and unplanned subscriptions. Pass `--message` to include saved message text. |
| `schedule set` | `mms schedule set codex --start 09:00 --end 18:00 --zone UTC --days mon-fri --break 12:00-13:00 --active-minutes 180 --reserve 15 --reminder on` | Creates or updates only the options you pass. Pass `--allowance ID-START` if a provider has more than one subscription. |
| `schedule preview` | `mms schedule preview codex --active-minutes 180 --learn` | Previews workdays, calculated first resets, waiting times, local history (`--learn`) and dry-run checks without saving. |
| `schedule skip` / `unskip` | `mms schedule skip codex` | Skips or restores the next planned request for one workday (`mms schedule unskip codex`). |
| `schedule on` | `mms schedule on claude` | Reviews and enables the saved schedule in a terminal. Use `codex` for Codex. |
| `schedule off` | `mms schedule off --all` | Switches automatic sending off for one subscription (`mms schedule off codex`) or all of them. |
| `pause` / `resume` | `mms pause` | Pauses or resumes scheduling (`mms resume`). Only confirmed schedules can send. |
| `suggest` | `mms suggest` | Names another connected subscription with confirmed capacity when a limit is used up. |
| `activity` | `mms activity --provider codex --limit 10` | Shows recorded requests and blocked starts, newest first (20 by default). Reads no provider. Supports `--provider`, `--outcome`, `--from YYYY-MM-DD`, `--until YYYY-MM-DD` and `--limit`. |
| `history` | `mms history` | Shows how many days usage readings are kept. Reads no provider. |
| `history keep` | `mms history keep 14` | Sets how many days readings are kept (`0` stops recording). Shortening retention deletes older readings at once and asks first (or needs `--yes`). |
| `history clear` | `mms history clear` | Deletes saved usage readings and blocked-start reasons while keeping schedules, settings, sign-ins, Activity requests, claimed reminders and queued tasks. Asks first (or needs `--yes`). |
| `report` | `mms report --output diagnostics.txt` | Reads connected providers and prints or saves a diagnostics report without personal data. Refuses to overwrite an existing file without `--force`. |

Pass `--help` after `mms` or any command to see all options.

### Scripts and `--json`

`status`, `providers`, `schedule`, `schedule preview`, `suggest` and `activity` accept `--json` for machine-readable output:

```sh
mms status codex --json
mms activity --provider codex --outcome blocked --from 2026-01-01 --until 2026-12-31 --limit 10 --json
```

Commands that edit files or delete data (`use` for an unfamiliar path, `history keep` with fewer days, `history clear`) refuse to run without a terminal unless you pass `--yes`.

Exit codes:

- `0`: command succeeded, or live `mms` quit cleanly.
- `1`: command failed, was cancelled or refused, storage could not be read, or another running MilkMySub already holds the lock.
- `2`: invalid arguments, options or dates, or `mms` with no command run without a terminal.
- `130`: one-shot command stopped with Ctrl+C.

Each `mms status` run reads the connected provider CLIs. If you call it from a script or status bar, do not run it more often than every five minutes.

### Running alongside the desktop app

Live `mms` and the desktop app share the same [data folder](#data-folders) and single-instance lock, so only one running app may be open at a time.

- **One running copy:** if the desktop app (or another live `mms`) is already open, starting `mms` prints a short notice and exits with `1` without bringing the desktop window forward. Quit one before opening the other.
- **One-shot commands while live `mms` is open:** one-shot commands (`mms pause`, `mms resume`, `mms connect`, `mms disconnect`, `mms use`, `mms schedule set`, `mms status`, `mms activity`) take no instance lock and run anytime. Changes they save take effect in an open live `mms` within a few seconds.
- **One-shot commands while the desktop app is open:** an open desktop app keeps its own connection list until it restarts. `mms pause` still holds in an open desktop app because the scheduler checks the saved pause before each start, though the window may show the old state until it restarts; `mms resume` does not unpause a paused open desktop app until you resume it there or restart it.
- **Scheduling and reminders** run only while the desktop app or live terminal is open.

## What to know

- **Check your provider first.** Local scheduled messages support Claude Code 2.1.358 using a Claude subscription and Codex 0.180.0 using ChatGPT Plus. Check [provider limitations](providers/README.md) and turn off paid extras. Claude cannot verify that setting. OpenCode and queued tasks cannot send.
- **Check Activity after the planned time.** A request needs a useful early start, a matching account, fresh limits above your reserve, and no active short window. When the CLI omits window state, zero usage without a future reset counts as unused. Usage may round to zero. The app attempts one message per eligible workday. It skips late starts after ten minutes or when work begins. If delivery is uncertain it never resends.
- **The app must be open.** Reminders and checks stop when you quit. On macOS and Windows, **Close to tray** keeps the app open without a window. **Start at login** opens the app when you sign in to the computer. Both are off by default.
- **Sleep stops the app.** After the computer wakes, the app reads the providers again. It does not catch up on an old request. It drops a reminder that no longer helps.
- **Values can be old or missing.** Each limit shows its observation time. Waiting times are estimates. An early request can move a reset, but it cannot increase your allowance.
- **Your data stays on this computer.** The app has no account and no telemetry. The database is not encrypted. The provider CLIs contact their own services. The app saves a report only to a file that you choose.

## Update

Updates are manual. For the CLI, quit `mms` and back up the [data folder](#data-folders). Verify the new executable before replacing the previous one in your bin directory. For a Cargo install, repeat the Cargo command.

For the desktop app, follow these steps.

1. Select **Quit** in the app. Do not only close the window.
2. Copy the [data folder](#data-folders) to a safe place. The app does not make this backup.
3. Install the new package over the old one.
   - **Windows:** Keep **Delete app data** cleared if the old uninstaller opens. Use the same folder.
   - **AppImage:** Replace the file. Keep its name and folder, because **Start at login** uses that path.
4. Open the app. Check that your schedules and the pause are the same as before.

An update keeps your settings, pause, schedules, consent and request history. A request with an unknown result counts as sent. The app does not send it again.

If you moved the app, clear **Start at login** and select it again. This replaces the entry. If you use the Claude Code helper, open **Settings** and update its path there.

### If the database does not open

The app still opens. It shows the reason and stops all automatic requests. A failed database update changes nothing.

1. Quit all copies of the app.
2. Copy the data folder. Do not delete or edit the original.
3. Follow the step in the app: free disk space, correct the folder permissions, or close the other program that uses the database.
4. Open the app again.
5. If the app reports a newer database, install the newer app. An old app cannot read a newer database.
6. If the update still fails, keep the copy and report the problem. Do not attach the database, because it contains your account labels, messages and queued data.

You can go back to the old app only together with the backup from before the update. Quit the app before you restore the folder. That backup does not know later requests. Keep scheduling paused until the next workday.

## Uninstall

For the CLI, quit `mms` and remove the executable you placed in your bin directory, or run `cargo uninstall mms-cli` for a Cargo install. Keep the shared data folder if you still use the desktop app.

For the desktop app, do these steps in this order. They do not remove a provider CLI or its sign-in.

1. If you use the Claude Code helper, open **Settings → Claude Code → Status line**. Select **Preview removal** and confirm it. This restores your own status line command. If the app no longer opens, follow the [manual steps](providers/claude-code.md#the-status-line-helper).
2. Clear **Start at login**.
3. Select **Quit**.
4. Remove the app.
   - **macOS:** Move MilkMySub from Applications to the Trash.
   - **Windows:** Use **Settings → Apps → Installed apps**. Select **Delete app data** only if you also want to remove your data.
   - **Debian package:** Run `sudo apt remove milk-my-sub`.
   - **AppImage:** Delete the file.
5. If you removed the app before step 2, delete the login entry.
   - **macOS:** Delete `~/Library/LaunchAgents/MilkMySub.plist`.
   - **Windows:** The uninstaller deletes the entry.
   - **Linux:** Delete `~/.config/autostart/MilkMySub.desktop`.
6. Run your provider CLI once. Check that it still works and that you are still signed in.

### Data folders

To remove your data, delete these folders after step 4. You cannot undo this. Delete only folders with the name `com.ankojh.milkmysub`.

| System | Data | Cache and web view |
| --- | --- | --- |
| macOS | `~/Library/Application Support/com.ankojh.milkmysub` | The same name in `~/Library/Caches` and `~/Library/WebKit` |
| Windows | `%APPDATA%\com.ankojh.milkmysub` | `%LOCALAPPDATA%\com.ankojh.milkmysub` |
| Linux | `~/.local/share/com.ankojh.milkmysub` | `~/.cache/com.ankojh.milkmysub` |

On Linux, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_CONFIG_HOME` can change these locations.
