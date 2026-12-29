<div align="center">
  <img src="src-tauri/icons/icon.svg" alt="MilkMySub icon" width="108" height="108" />
  <h1>MilkMySub</h1>
  <p><strong>Start your 5-hour AI limit clock before you even wake up.</strong></p>
  <p>
    A local-first desktop app &amp; live terminal CLI that sends a small pre-work message to <strong>Codex</strong> or <strong>Claude Code</strong> before your workday starts (so your 5-hour window resets right around lunch) and tracks all your subscription limits in one place.
  </p>
  <p>
    <strong>If MilkMySub saves you time, please give this repo a ⭐ Star on GitHub!</strong>
  </p>
  <p>
    <a href="https://mms.ankojh.com">Website</a> ·
    <a href="#download">Download</a> ·
    <a href="#terminal--cli-mms">Terminal &amp; CLI</a> ·
    <a href="docs/user-guide.md">User Guide</a> ·
    <a href="docs/architecture.md">Architecture</a>
  </p>
</div>

---

## Why MilkMySub?

Rolling 5-hour AI subscription windows start ticking the moment you send your first message. If you start coding at 9:00 AM and hit your cap at noon, you sit stuck waiting two hours for the window to roll over.

**MilkMySub sends a tiny starter message before you wake up or sit down to work, kicking off your 5-hour limit clock early without ever touching your passwords, tokens, or API keys.**

- **Kick off your 5-hour window before work:** Enter your work hours and breaks to see how a pre-work message (for example at 6:45 AM) lines up your reset with lunch. Get gentle reminders or opt in to automatic scheduled first messages.
- **Every limit in one glance:** Track 5-hour and weekly usage across Codex, Claude Code, and OpenCode with clear status moods (**Full udder**, **Flowing**, **Last drops**, **Milked dry**), exact reset countdowns, and honest observation timestamps.
- **Smart "While you wait" fallbacks:** When one subscription runs dry, MilkMySub points to another connected subscription with confirmed capacity (and zero paid-overage risk) until your reset lands.
- **Desktop app + live terminal TUI:** Use the native macOS, Windows, and Linux app, or run `mms` straight in your terminal or `tmux` session. Both share one local SQLite database.
- **Coming soon (automated background tasks):** Can't finish your tokens before a reset? Queue up a task you want done and MilkMySub will automatically run it in the background for you while you are away so none of your allowance goes to waste.
- **100% local & zero telemetry:** Reuses the CLIs you already signed into. No accounts, no cloud sync, no credentials stored, and no tracking.

<p align="center">
  <img src="docs/images/overview.png" alt="MilkMySub Overview showing subscription usage meters and reset countdowns" width="88%" />
  <br />
  <em>Overview: real-time 5-hour &amp; weekly limits, reset countdowns, and status moods.</em>
</p>

<p align="center">
  <img src="docs/images/schedule.png" alt="MilkMySub Schedule comparing waiting time with and without an early first request" width="88%" />
  <br />
  <em>Schedule: preview how a pre-work message cuts mid-day waiting time before you enable anything.</em>
</p>

---

## Supported Providers

MilkMySub works with your existing local CLI sign-ins and never asks for passwords, OAuth tokens, or API keys.

| Provider | Tested CLI | What MilkMySub shows | Opt-in pre-work start |
| --- | --- | --- | --- |
| **Codex** | `0.180.0` | Account, plan, 5-hour &amp; weekly limits, reset times, "While you wait" capacity | Yes (ChatGPT Plus) |
| **Claude Code** | `2.1.358+` | Sign-in, 5-hour &amp; weekly limits and reset times directly via `/usage` (plus optional desktop status-line fallback) | Yes (Claude subscription) |
| **OpenCode** | `1.19.6` | Installed CLI &amp; saved provider list (OpenCode does not yet report Go usage) | Not yet available |

> See the [Provider Compatibility Report](docs/providers/README.md) for CLI requirements, billing safeguards, and current limitations. Always turn off paid extra usage / credits with your provider before enabling scheduled starts.

---

## Download

### Prebuilt terminal app

Look for **MilkMySub CLI** (tag `cli-v…`) on [GitHub Releases](https://github.com/ankojh/MilkMySub/releases). Grab one executable and its release's `SHA256SUMS`. No Rust, Node.js, or desktop app required. If there's no CLI release yet, [install with Cargo](#terminal--cli-mms).

| Computer | File |
| --- | --- |
| Mac with Apple silicon | `mms-macos-arm64` |
| Intel Mac | `mms-macos-x64` |
| Linux x64 (Ubuntu 24.04) | `mms-linux-x64` |
| Windows x64 | `mms-windows-x64.exe` |

[Verify and install the file as `mms`](docs/user-guide.md#install-mms) before running it. The Mac builds use ad hoc signatures without Developer ID or notarization. Windows and Linux binaries are unsigned. If your OS blocks a download, use Cargo below.

### Desktop app

[Build the desktop app locally](#develop) with `npm ci` and `npm run package`. The installer goes into `target/packages/`. Signed desktop releases have a separate [release process](docs/releasing.md).

---

## Terminal & CLI (`mms`)

Use `mms` as a live interactive terminal app or run one-shot commands over SSH. No GUI, Tauri, or WebKit required.

### Install from source

With stable Rust, Cargo, and a native C toolchain installed, run this from any folder.

```sh
cargo install --locked --git https://github.com/ankojh/MilkMySub.git mms-cli
```

### Live terminal app

```sh
mms                  # Launch the live 5-tab TUI (Overview, Schedule, Activity, Settings, Queue)
tmux new -s mms mms  # Keep monitoring & pre-work scheduling running over SSH
```

### Everyday one-shot commands

```sh
mms providers                                  # Detect installed CLIs and connection state
mms connect                                    # Connect all responding provider CLIs
mms status                                     # Snapshot of plans, usage bars, and reset times
mms status codex --json                        # Machine-readable JSON for scripts & status bars
mms schedule preview codex --active-minutes 180 --learn
mms schedule set codex --start 09:00 --end 18:00 --zone UTC --days mon-fri --break 12:00-13:00
mms schedule on codex                          # Review & opt in to pre-work scheduled starts
mms pause && mms resume                        # Pause or resume scheduling anytime
mms suggest                                    # See which other subscription has confirmed capacity
mms activity --limit 10                        # Audit past requests and blocked starts
```

> Run `mms --help` or check [Use the command line](docs/user-guide.md#use-the-command-line) for all subcommands, exit codes, and polling guidelines.

### Bonus: time-boxed prompt runner (`scripts/milk.sh`)

Run a single unattended prompt in an isolated Git worktree with API keys stripped from the environment (so you stay on your subscription, not metered billing):

```sh
scripts/milk.sh codex ~/Projects/app "Add a CSV export and test it"
scripts/milk.sh claude ~/Projects/app - --minutes 20 < task.md
```

---

## Privacy & Safety by Design

- **No credentials ever collected:** MilkMySub delegates to your already-signed-in CLIs and strips `OPENAI_API_KEY` / `ANTHROPIC_API_KEY` from spawned environments.
- **Strictly local:** All history, schedules, and activity live in a local SQLite database on your machine. Zero telemetry, zero analytics.
- **Opt-in & fail-safe:** Scheduling starts paused by default, requires explicit confirmation of the exact message and first start time, re-checks fresh limits & reserves before sending, and never retries an uncertain send.
- **Hardened CLI execution:** No shell invocation, symlink resolution, untrusted path rejection, and strict process-tree timeouts.

---

## Develop

Install **Node.js 24** and **stable Rust** (`rustfmt` + `clippy`), plus the [Tauri native prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS (`libwebkit2gtk-4.1-dev` on Ubuntu 24.04, Xcode Command Line Tools on macOS, or VS 2022 C++ Build Tools + WebView2 on Windows).

```sh
npm ci
cargo fetch --locked
npm run dev      # Launch the desktop app in development
npm run verify   # Format, typecheck, Vite build, UI tests, Clippy, Rust tests & debug Tauri build
```

For headless Rust-only checks without desktop dependencies:

```sh
cargo test --locked --workspace --exclude milkmysub
```

### More Documentation

- [**Landing Page (`site/`)**](site/): Static marketing site for `mms.ankojh.com`.
- [**User Guide**](docs/user-guide.md): Detailed install, quick start, CLI reference, updates, and uninstall instructions.
- [**Provider Compatibility**](docs/providers/README.md): Tested CLI versions, capability matrix, and limitations.
- [**Architecture & Specification**](docs/architecture.md): Full technical design, crate layout, SQLite schema, scheduler rules, and security boundaries.
- [**Releasing**](docs/releasing.md) & [**Verification Record**](docs/release-verification.md): Maintainer build, signing, and verification docs.
