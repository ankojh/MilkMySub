# MMS-026 · Assess Cursor, GitHub Copilot, and Gemini CLI support

**Milestone** After the first release

**Requires** [MMS-005](../01-foundation/MMS-005-capability-audit.md), [MMS-009](../02-providers/MMS-009-refresh.md)

[Ticket index and shared requirements](../README.md)

## Outcome

The project has a documented path for additional providers without assuming that each CLI uses five-hour periods.

## Implementation

1. Create one compatibility report per provider. Use official CLI documentation and supported status commands. Record installation paths, login methods, version ranges, available subscription fields, plan rules, limits, and account scope.
2. Separate local statistics from provider-reported allowance. Check whether the CLI can identify paid usage, distinguish inactive periods, and run an approved isolated request. Record unavailable operations explicitly.
3. Build a small registration example for a monitor-only adapter using synthetic fixtures. Reuse the discovery, refresh, and UI contracts. Avoid provider-specific branching in the scheduler.
4. Produce a separate implementation proposal for each viable adapter. Prioritize reliable read-only monitoring. Do not activate automation from the research results alone.

## Acceptance tests

- [x] Each of the three reports contains dated evidence, a supported or unavailable status per field, and a recommended next step.
- [x] An adapter with no five-hour period still renders its available data. The scheduler cannot select it for early starts.
- [x] The example adapter passes the shared contract tests. No user account or model request is necessary.
