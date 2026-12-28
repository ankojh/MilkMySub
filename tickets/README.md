# MilkMySub implementation tickets

MilkMySub is a standalone desktop app for macOS, Linux, and Windows. It reads subscription details from the user's installed AI command-line tools. It helps the user choose when to start a usage period to reduce waiting during work hours.

**Start with [MMS-001](01-foundation/MMS-001-workspace.md).** This repository contains the implementation plan. The application still needs implementation.

## How to assign work

1. Select one ticket. Check its direct dependencies in the tables below. Complete the dependencies first.
2. Give the agent this index and the selected file. Use the assignment text below. The ticket ID stays the same if the file moves.
3. Ask for the test results and the remaining limitations. Record the tested OS and CLI versions. Treat missing live evidence as a gap.
4. Keep the first release independent of the optional features. Work on different provider adapters can proceed in parallel after the shared contracts and compatibility checks.

> Implement only the selected MilkMySub ticket. Read tickets/README.md and the linked requirements first. Follow the repository instructions. Run the relevant acceptance tests. Use synthetic accounts and a fake clock by default. Report changed files, test commands, results, and unresolved risks. Ask before using real allowance, staging, committing, or pushing.

## Delivery order

| Stage | Result | Tickets |
| --- | --- | --- |
| 1 | Build the app and establish the CLI and data contracts. | 001–005 |
| 2 | Show real CLI subscription data without sending prompts. | 006–012 |
| 3 | Preview the schedule and enable one approved request where supported. | 013–019, 027 |
| 4 | Verify the workflow and build desktop installers. | 020–021 |
| Later | Add local estimates, provider suggestions, optional jobs, and other providers. | 022–026 |

The numbers identify work areas. The dependencies below determine when work can start. For example, the planner can start after MMS-002. The shared refresh service can use a fake adapter before the real adapters are ready.

## Product decisions

- Use Rust for the backend, provider processes, local data, and scheduling. The proposed desktop stack is Tauri 2, React, TypeScript, and SQLite. Use Python only if a specific integration needs it. Keep setup free of manual runtime installation.
- Use the provider CLI's existing sign-in. A user with a working installation should see available subscription details without a second login. Support partial information. Never request pasted session tokens, read private credential stores, or scrape a browser.
- Track usage by the subscription that pays for a request. Several agents can use one allowance. Never send a separate message to each agent that uses that same allowance.
- Make monitoring useful before asking for scheduling consent. No prompts during discovery, inspection, preview, or routine refresh. The app requires no separate cloud account, coding editor, or agent manager.
- Run the scheduler in the desktop process. A tray or window action can keep it available. Start at login is optional. A sleeping or powered-off device cannot run a local request. Show the missed event after resume.
- Keep first-release starts short and isolated from user projects. Use one approved message per eligible pool and workday. Automatic work on spare allowance is a separate opt-in feature.
- Treat the times, thresholds, and retention periods in these tickets as initial product defaults. Derive actual plan limits and reset behavior from verified provider information.

## Provider coverage for the first release

| Provider | Source to verify | Behavior when evidence is incomplete |
| --- | --- | --- |
| Codex | CLI app server account and rate limit methods | Show known meters. Disable starts when the account or window rule is uncertain. |
| Claude Code | CLI authentication status and supported limit observations | Mark old data clearly. Offer optional status line setup or a reminder. |
| OpenCode Go | CLI provider list and any supported subscription status operation | Show verified details only. A configured provider alone does not prove Go membership. |

A plan can have short, weekly, monthly, and shared limits. A short reset does not replenish a longer allowance. Always check the relevant limits together. Never rely on the provider name to determine a period length. Keep unsupported accounts in monitoring mode.

## Example for a first-use period

Assume work from 09:00 to 18:00, a five-hour period, three hours of active use per allowance, and no breaks. Assume immediate use after a reset during work. Ignore the small cost of the first message for this example.

| First request | Available work intervals | Waiting intervals | Total wait |
| --- | --- | --- | --- |
| 09:00 | 09:00–12:00 and 14:00–17:00 | 12:00–14:00 and 17:00–18:00 | 3 h |
| 07:00 | 09:00–12:00, 12:00–15:00, and 17:00–18:00 | 15:00–17:00 | 2 h |

The first request can change the waiting time. It cannot increase the subscription allowance. The planner must also compare the result with a day without an early request.

## Ticket index

### Foundation

| Ticket | Outcome | Requires |
| --- | --- | --- |
| [MMS-001](01-foundation/MMS-001-workspace.md) | Create the Rust workspace and desktop shell | None |
| [MMS-002](01-foundation/MMS-002-contracts.md) | Define subscription and usage data contracts | MMS-001 |
| [MMS-003](01-foundation/MMS-003-storage.md) | Store settings, usage samples, and scheduled actions locally | MMS-002 |
| [MMS-004](01-foundation/MMS-004-cli-runtime.md) | Find and run provider CLIs safely on each OS | MMS-002 |
| [MMS-005](01-foundation/MMS-005-capability-audit.md) | Verify supported CLI operations and billing behavior | MMS-004 |

### Provider integrations

| Ticket | Outcome | Requires |
| --- | --- | --- |
| [MMS-006](02-providers/MMS-006-codex.md) | Read Codex subscription details and usage limits | MMS-005 |
| [MMS-007](02-providers/MMS-007-claude.md) | Read Claude Code account data and usage observations | MMS-005 |
| [MMS-008](02-providers/MMS-008-opencode-go.md) | Separate OpenCode Go subscriptions from other OpenCode providers | MMS-005 |
| [MMS-009](02-providers/MMS-009-refresh.md) | Coordinate provider refreshes and account changes | MMS-003, MMS-004 |

### Desktop experience

| Ticket | Outcome | Requires |
| --- | --- | --- |
| [MMS-010](03-desktop/MMS-010-setup.md) | Connect existing CLI accounts on first launch | MMS-006, MMS-007, MMS-009 |
| [MMS-011](03-desktop/MMS-011-overview.md) | Show live allowances and reset times in one window | MMS-009 |
| [MMS-012](03-desktop/MMS-012-tray.md) | Support tray controls, login startup, and a window fallback | MMS-011 |

### Scheduling

| Ticket | Outcome | Requires |
| --- | --- | --- |
| [MMS-013](04-scheduling/MMS-013-planner.md) | Calculate the best first request time for each workday | MMS-002 |
| [MMS-014](04-scheduling/MMS-014-eligibility.md) | Check consent, plan limits, and billing before a request | MMS-009, MMS-013 |
| [MMS-015](04-scheduling/MMS-015-codex-start.md) | Send one isolated Codex subscription request | MMS-006, MMS-014 |
| [MMS-016](04-scheduling/MMS-016-claude-start.md) | Send one isolated Claude Code subscription request | MMS-007, MMS-014 |
| [MMS-027](04-scheduling/MMS-027-opencode-start.md) | Send one isolated OpenCode Go subscription request | MMS-008, MMS-014 |
| [MMS-017](04-scheduling/MMS-017-dispatcher.md) | Run scheduled requests once and recover after sleep or failure | MMS-012, MMS-014, MMS-027 |
| [MMS-018](04-scheduling/MMS-018-schedule-ui.md) | Edit schedules and preview the next workday | MMS-010, MMS-011, MMS-014 |
| [MMS-019](04-scheduling/MMS-019-activity.md) | Explain scheduled actions and send useful notifications | MMS-017, MMS-018 |

### Verification and distribution

| Ticket | Outcome | Requires |
| --- | --- | --- |
| [MMS-020](05-release/MMS-020-integration.md) | Verify the complete workflow on macOS, Linux, and Windows | MMS-008, MMS-015, MMS-016, MMS-019, MMS-027 |
| [MMS-021](05-release/MMS-021-distribution.md) | Package and document the standalone desktop app | MMS-020 |

### Optional features

| Ticket | Outcome | Requires |
| --- | --- | --- |
| [MMS-022](06-optional/MMS-022-estimates.md) | Estimate time to exhaustion from local observations | MMS-019 |
| [MMS-023](06-optional/MMS-023-recommendations.md) | Suggest an available provider during a wait | MMS-011, MMS-014 |
| [MMS-024](06-optional/MMS-024-queue.md) | Configure an optional queue for unused allowance | MMS-019 |
| [MMS-025](06-optional/MMS-025-background-work.md) | Run approved read-only jobs within the current period | MMS-020, MMS-024 |
| [MMS-026](06-optional/MMS-026-more-providers.md) | Assess Cursor, GitHub Copilot, and Gemini CLI support | MMS-005, MMS-009 |

### Command line

| Ticket | Outcome | Requires |
| --- | --- | --- |
| [MMS-028](07-cli/MMS-028-status.md) | Read subscriptions from the terminal | MMS-009 |
| [MMS-029](07-cli/MMS-029-providers.md) | Connect providers from the terminal | MMS-028 |
| [MMS-030](07-cli/MMS-030-schedule.md) | Plan schedules from the terminal | MMS-028, MMS-029 |
| [MMS-031](07-cli/MMS-031-activity.md) | Activity, history, report and the guide | MMS-030 |
| [MMS-032](07-cli/MMS-032-claude-limits.md) | Read Claude limits without a status line | MMS-031 |
| [MMS-033](07-cli/MMS-033-live.md) | Open `mms` as a running app | MMS-032 |
| [MMS-034](07-cli/MMS-034-live-edit.md) | Change providers, schedules, reminders and history inside `mms` | MMS-033 |
| [MMS-035](07-cli/MMS-035-live-queue.md) | The task queue in the running app | MMS-034 |

## Completion requirements for every ticket

- Follow the scope and acceptance tests in the selected ticket. Keep changes small enough to review separately.
- Add automated tests for normal use, missing data, and failures. Keep provider fixtures synthetic and deterministic. Never commit local CLI output or account information.
- Run the repository checks for the affected Rust and UI components. Record missing platforms or dependencies. Link to CI results when available.
- Document changes to commands, permissions, local storage, supported provider versions, and user recovery steps.
- For a user interface change, verify keyboard access, visible focus, readable status text, and clear failure states.
- For a scheduler change, include the expected and actual number of model requests. Test cancellation, duplicate prevention, and recovery after interruption.
- Preserve the distinction between plan data, observed usage, and estimates in the UI and documentation.
