# MMS-020 · Verify the complete workflow on macOS, Linux, and Windows

**Milestone** First release

**Requires** [MMS-008](../02-providers/MMS-008-opencode-go.md), [MMS-015](../04-scheduling/MMS-015-codex-start.md), [MMS-016](../04-scheduling/MMS-016-claude-start.md), [MMS-019](../04-scheduling/MMS-019-activity.md), [MMS-027](../04-scheduling/MMS-027-opencode-start.md)

[Ticket index and shared requirements](../README.md)

## Outcome

The release has a repeatable test that covers the complete path from installation discovery to a verified session start.

## Implementation

1. Wire the registered production adapters to refresh, plan, preflight, execution, and Activity. Keep unsupported capabilities disabled. Include a test-only registry of fake CLI binaries built from Rust for each OS.
2. Test a clean profile with synthetic accounts and an injected clock. Run onboarding, view both supported and partial data, preview, enable a schedule, dispatch a request, and display the confirmed reset. Check the process invocation count and SQLite records.
3. Add scenarios for malformed output, stale passive data, paid fallback, an unexpected account switch, CLI replacement, overlapping aliases, interrupted writes, limited weekly allowance, and network loss. Include sleep and resume, a daylight saving change, and two concurrent launches.
4. Separate unattended CI from manual checks for native menus, OS permissions, and provider-supported live account behavior. Never use real subscription credentials in CI. Produce a three-OS verification table with evidence and named gaps.
5. Measure idle resource use in a release build. Record CPU time, memory, process count, and provider invocation frequency for 15 minutes. Verify that a paused scheduler has no dispatch loop and a countdown makes no CLI calls.
6. Publish a compatibility matrix by tested CLI version, login mode, and capability. Distinguish fixture results from live provider verification. Flag missing first-release functionality explicitly.

## Acceptance tests

- [x] A virtual workweek runs without waiting in real time. Verify dates, estimated wait, actual invocation times, and attempts per pool.
- [ ] Run the matrix on all three OS families. A failing provider must leave healthy providers usable. A blocked case must launch zero model calls.
- [ ] Test a build with no CLI installed. Test first launch offline, a fresh sign-in, a crash after sending, and recovery without a duplicate.
- [x] Supply a [manual release checklist](../../docs/release-verification.md#manual-release-checklist) for a consenting test account. Only advertise automatic starts for combinations with evidence. If no real provider can start safely, report the scheduler milestone as blocked.
