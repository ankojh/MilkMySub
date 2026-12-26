# MMS-002 · Define subscription and usage data contracts

**Milestone** First release

**Requires** [MMS-001](../01-foundation/MMS-001-workspace.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A provider can report partial data without a false balance, reset time, or account match.

## Implementation

1. Define ProviderId, InstallationId, AccountRef, PoolId, MeterId, and Snapshot in Rust. Use opaque local IDs for UI events. Scope a pool to the billing account and workspace. Keep separate limits for model groups.
2. Include CLI version, source, observation time, account label, plan, authentication type, and billing mode when available. Separate subscription, metered, mixed, and unknown modes.
3. Represent each limit with optional used percentage, native units, duration, reset instant, scope, and rule. Distinguish first-use, fixed, rolling, and unknown rules. Include weekly, monthly, and account-wide limits. Validate units and UTC timestamps.
4. Separate active, inactive, exhausted, and unknown window states from fresh, stale, and unavailable observations. Record the reason for missing fields. A zero percentage alone cannot prove inactivity.
5. Define adapter operations for discovery, inspection, limit refresh, and bounded request execution. Expose capabilities independently. Include errors for expired login, permission denial, incompatible CLI, timeout, provider throttling, and unavailable fields.
6. Export versioned UI types and example fixtures. Add a fake provider, an injectable wall clock, and a monotonic timer for later tests.

## Acceptance tests

- [x] Round-trip a multi-pool account, a weekly-only plan, an unknown plan, and an account with no reset time through Rust and TypeScript.
- [x] Reject negative values, nonfinite percentages, and invalid timestamps. Preserve valid zero and 100 percent.
- [x] Show that two CLIs can refer to one confirmed pool. Two accounts with the same label must stay separate.
- [x] A fixture with missing usage returns unknown. It cannot enable a scheduled request.
