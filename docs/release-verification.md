# Release verification

**The scheduler milestone is blocked.** No provider is cleared for an automatic start. Do not advertise automatic starts. Use reminders until the provider permission and technical evidence in the [compatibility report](providers/README.md) are complete.

## Evidence by platform

CI runs `npm run verify` with synthetic data. It does not sign in or send a real model request.

| Platform | Automated evidence | Native and live evidence | Gap |
| --- | --- | --- | --- |
| Linux, Ubuntu 24.04 | [Verify run 52051374154](https://github.com/ankojh/MilkMySub/actions/runs/52051374154) passed at `313d57c`: 161 UI tests and 321 Rust tests. Signed-out CLI checks are in the [provider report](providers/README.md). | No signed-in provider trial recorded. | Native release walkthrough and idle measurement remain open. |
| Windows Server 2025, x64 | The same Verify run passed at `313d57c`: 161 UI tests and 314 Rust tests. | No native walkthrough or signed-in provider trial recorded. | First run, tray, permissions, idle measurement and live provider behavior remain open. |
| macOS 26.7.3, arm64, Apple M5 Pro | The same checks passed locally on the code of `a0a3ae7` with Rust/Cargo 1.101.0, Node 24.22.0 and npm 11.19.1: 162 UI tests, 321 Rust tests, format, Clippy and Tauri debug build. The same Verify run passed at `313d57c` on the macOS 26 arm64 runner: 161 UI tests and 319 Rust tests. | No native walkthrough or signed-in provider trial recorded. | First run, tray, permissions and live provider behavior remain open. See the idle measurement below. |

These results are from 27 December 2026. The CI run includes all changes to the app up to MMS-025. MMS-026 added only documents, tests and a test helper. Run the matrix again for the release revision. Record the run URL, revision, OS version and result here. A passed test with fake data is not a live provider result.

## macOS idle measurement

On 27 December 2026, a local release build ran for 900 seconds on the Mac listed above. This build used `31fe14f` with the first MMS-020 pause change. It predates the final retry and locking changes. The scheduler was paused with no pending work. Overview had a simulated Codex account and a future reset. The profile used a separate home directory and the Rust fake CLI.

After five seconds of startup, `ps` sampled the app every five seconds. The host used 1.02 seconds of CPU time. Its resident memory ranged from 108,320 to 113,120 KiB, with a median of 109,120 KiB. Each sample showed one process in the app's process tree. This count excludes separate system WebKit services and can miss short CLI runs.

The fake CLI recorded one version check and one account read at startup. It recorded three more read-only sessions during the measurement. SQLite recorded zero dispatch attempts. The CLI received zero model requests. The process counts alone cannot identify which event caused each refresh. The separate Overview test checks the countdown.

## Packages

On 27 December 2026, `npm run package` built an unsigned arm64 DMG on the Mac listed above, from `63f5155` with the MMS-021 changes. The DMG passed `hdiutil verify`. The app copied from it had a valid ad hoc signature. The helper in this copy ran with empty synthetic input. The app itself was not opened, because it can find real CLI sign-ins on this computer.

| Package | Build | Install and open | Signature |
| --- | --- | --- | --- |
| macOS arm64 | Passed locally and in CI | Open | Ad hoc only. Developer ID and notarization are open. |
| macOS Intel | Passed in CI | Open | Ad hoc only. Developer ID and notarization are open. |
| Windows x64 | Passed in CI | CI installed, reinstalled and uninstalled it. The login entry stayed during the upgrade steps and was removed at the end. Nobody has opened the app. | None. Signing is open. |
| Linux x64 deb and AppImage | Passed in CI | Open | None planned. Use the checksums. |

The [unsigned release build](https://github.com/ankojh/MilkMySub/actions/runs/52045520767) passed on 27 December 2026 for `e483a30`, including the check of the complete set. These packages do not include MMS-022 to MMS-025. Build them again before a release. A signed build and the publication workflow have not run. Synthetic files showed that the package check refuses a changed file, another commit and an unsigned set. A [storage test](../crates/storage/src/tests.rs) upgrades a paused version 7 database with one pending and one uncertain request. Neither request repeats. The Linux test in [login.rs](../src-tauri/src/login.rs) replaces an old login entry in a temporary home. It passed in the Linux job of the [CI run for MMS-021](https://github.com/ankojh/MilkMySub/actions/runs/52044769436).

## Repeat the automated checks

Use the [project setup](../README.md) and run `npm run verify` on each OS. For the scheduling checks alone, run `cargo test --locked -p mms-dispatch`. All simulated starts use test permission, a fake clock and temporary SQLite storage. The release build excludes test permission.

Run `cargo test --locked -p mms-providers --test workflow` for the [clean-profile test](../crates/providers/tests/workflow.rs). It passed locally on macOS. The Codex adapter discovers a Rust fake CLI in an isolated home. The test saves the setup choices directly, refreshes the account and enables the previewed schedule. Test data supplies the missing proof of an inactive window. One synthetic request at 10:00 UTC produced one accepted SQLite attempt. Activity showed the reported reset at 15:00 UTC. With production permission, the app refused to enable the saved schedule and sent zero additional requests.

The [workweek test](../crates/dispatch/tests/dispatch/schedules.rs) saves and enables the schedules that it previews. On each workday from 5 to 9 January 2026, the estimate for work from 09:00 to 18:00 UTC falls from 180 to 120 minutes of waiting. The test checks these results against the clock and the ledger.

| Synthetic pool | Expected requests | Observed requests | SQLite results |
| --- | --- | --- | --- |
| Codex | 1 per day | 5 at 07:00 UTC, one each day | 5 accepted attempts, each with a reported reset at 12:00 UTC |
| Claude Code offline | 0 | 0 | 5 skipped attempts. Each day includes a failed read. |

The [provider matrix](providers/README.md) records the signed-out versions and the evidence for each capability. The following tests use synthetic accounts. They cannot establish provider permission or real billing behavior.

| Check | Existing evidence |
| --- | --- |
| Missing CLI, offline setup, sign-in and partial data | [Setup UI](../src/Setup.test.tsx), [desktop commands](../src-tauri/src/main.rs) and [Overview](../src/Overview.test.tsx) |
| Malformed answers, account change and CLI replacement | [Codex protocol](../crates/providers/tests/codex.rs) and [installation catalog](../crates/providers/tests/catalog.rs) |
| Old passive data, paid fallback and weekly reserve | [Refresh](../crates/refresh/tests/refresh.rs) and [eligibility](../crates/scheduler/tests/decide.rs) |
| Aliases, concurrent dispatchers, failed writes, sleep and restart after sending | [Dispatcher](../crates/dispatch/tests/dispatch/main.rs) checks for one send per pool and no repeat after an uncertain result. [Schedules](../crates/dispatch/tests/dispatch/schedules.rs) checks both daylight saving changes. |
| Queued tasks | [Runner](../crates/dispatch/tests/dispatch/run.rs) checks one task for each period, each reason to stop, and no repeat after a crash. The [workflow test](../crates/providers/tests/workflow.rs) checks the approved text, the empty folder and an unchanged repository. Both check that the shipped permissions run no task. |
| Paused scheduler and countdown | The [dispatcher](../crates/dispatch/src/lib.rs) waits without a timer after recovery and completion of pending work. The [Overview test](../src/Overview.test.tsx) checks that a tick makes no refresh call. Expiry requests one refresh. |

These checks use separate test processes and a mock desktop. A native first launch without a CLI, an offline launch followed by a fresh real sign-in, and two simultaneous native launches still need manual checks.

## Earlier open checks

| Ticket | Review | Status |
| --- | --- | --- |
| MMS-005 | Discovery and signed-out inspection have fake and signed-out checks. Signed-in limit reads need a consenting account. | Open. |
| MMS-008 | [Tests](../crates/providers/tests/opencode.rs) cover empty, third-party and Go listings. Go and Go Teams cannot be distinguished from a key without a subscription. | Open for real account behavior. |
| MMS-010 | Automated setup coverage does not establish native first-run behavior. | Open on all three platforms. |
| MMS-012 | Automated control tests do not establish native tray access or the no-tray fallback on a desktop. | Open on all three platforms. |
| MMS-015 | The [fake CLI](../crates/providers/tests/codex.rs) receives one request. With no new reset, [Activity](../src/Activity.test.tsx) shows “Accepted” and “Next reset” with “Not observed”. | Covered by separate synthetic checks. |

## Manual release checklist

Use a separate test profile. Record OS and app versions, CLI versions, login mode, date, result and issue links. Do not record credentials, account identifiers, usage values or raw CLI output. Do not put live credentials in CI.

- [ ] Check `SHA256SUMS` and the signature of each package. On macOS, open a downloaded DMG on both processors and confirm that Gatekeeper accepts the app.
- [ ] On each OS, update an installed older version with **Start at login** on and scheduling paused. Confirm one login entry, the same pause and the same schedules.
- [ ] On each OS, follow the [uninstall steps](user-guide.md#uninstall). Confirm that no login entry remains, the earlier status line is back and the provider CLI is still signed in. With the AppImage, also confirm that the status line helper works after a restart of the app.
- [ ] On each OS, install and open the release build with no provider CLI. Check setup, keyboard access, visible focus, failure messages and recovery.
- [ ] On each OS, test first launch offline and recovery after the network returns. Check that one failed provider does not prevent use of another.
- [ ] On each OS, with a consenting account owner, follow the provider's own sign-in flow. Check the displayed account and available or missing limits. Record field presence only. Confirm that inspection sends no model request using a provider-supported method.
- [ ] Check native menus, notifications and permission states. On Linux check both tray and no-tray desktops. Confirm that the window remains reachable. Restore any test settings.
- [ ] Test pause, resume, sleep, restart and concurrent launches with synthetic data. Confirm the Activity result and that an interrupted send is not repeated.
- [ ] Measure a release build for 15 minutes on each OS. Record elapsed time, process count, CPU time, memory and provider invocation count, with OS, hardware and measurement method. Measure a paused scheduler and a visible countdown. Confirm no dispatch loop while paused and no CLI calls from the countdown.
- [ ] On each OS, compare the idle time from `mms-idle` with a clock. On Linux, check GNOME on Wayland and X11, and one other desktop that must give no answer. Confirm that no permission prompt appears.
- [ ] Review the [compatibility matrix](providers/README.md) and provider gaps for the exact CLI version and login mode. Do not infer a capability from a fixture.
- [ ] Only after provider clearance and explicit account-owner consent, use the applicable provider live procedure. Stop on unclear billing or permission. A failed or interrupted send may have reached the provider; do not retry it. The [Codex](providers/codex-live-start.md), [Claude](providers/claude-live-start.md) and [OpenCode](providers/opencode-live-start.md) procedures state their separate blockers.
- [ ] Record the new CI run and each completed manual result. Keep every unsupported or unverified capability marked as such.
