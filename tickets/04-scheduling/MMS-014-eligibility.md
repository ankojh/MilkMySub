# MMS-014 · Check consent, plan limits, and billing before a request

**Milestone** First release

**Requires** [MMS-009](../02-providers/MMS-009-refresh.md), [MMS-013](../04-scheduling/MMS-013-planner.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A scheduled start can run only on the intended subscription. Every skipped request has a reason the user can act on.

## Implementation

1. Implement a pure decision function. Accept the schedule revision, active account, verified capabilities, latest observations, pause state, attempt history, and current time. Return Allow, Skip, or Recheck with a reason and optional deadline.
2. Require explicit account permission and a verified first-use rule. Reject a different account, an active window, a disabled schedule, a duplicate slot, an unsupported CLI version, and a missed deadline.
3. Require a supported subscription route that cannot silently fall back to paid usage. Check CLI configuration and provider controls from the compatibility report. Never select a different account, API key, credit balance, or model to bypass a limit.
4. Check all applicable weekly, monthly, shared, and model-specific constraints. Distinguish absent limits confirmed by the plan from missing data. Apply the configured reserve. Document that a percentage threshold alone cannot guarantee a cost ceiling.
5. For active sources request a fresh reading at dispatch. Use a 60-second maximum observation age as a starting default. For passive sources require evidence that still proves eligibility. If the CLI cannot establish inactivity, offer a reminder and a manual check.
6. Keep only reason codes in the decision record. Give the UI a short explanation and a recovery action. Use the same logic for preview and actual execution.

## Acceptance tests

- [x] Build a table of decisions for signed out, account changed, weekly exhausted, unknown overage, active session, stale data, duplicate, paused, non-first-use, and eligible fixtures.
- [x] At exactly the reserve threshold, block the action. If a provider confirms that no weekly limit exists, omit that check.
- [x] Simulate a user request between preview and execution. A fresh active window cancels the scheduled send.
- [ ] A rejected or inconclusive decision must produce zero model calls. The UI must distinguish a temporary retry from a permanent limitation. *Zero calls are tested. Each reason has a kind and a text for the window, but no screen shows them yet (MMS-018, MMS-020).*
