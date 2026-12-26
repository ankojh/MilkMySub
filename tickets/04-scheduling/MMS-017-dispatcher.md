# MMS-017 · Run scheduled requests once and recover after sleep or failure

**Milestone** First release

**Requires** [MMS-012](../03-desktop/MMS-012-tray.md), [MMS-014](../04-scheduling/MMS-014-eligibility.md), [MMS-027](MMS-027-opencode-start.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A sleeping laptop, a second application instance, or a restart cannot cause a burst of messages.

## Implementation

1. Run one scheduler loop in the Rust desktop host. Inject the store, time source, planner, eligibility service, and adapter registry. Start with a fake executor. Use the real adapters only after their capability checks pass.
2. Arm a cancellable timer for the next event. Recalculate after a settings change, pause, resume, sign-in change, network recovery, wake event, time zone change, or wall clock jump. Use a low-frequency clock check where native notifications are unreliable.
3. Default to a ten-minute grace period after the scheduled time. Re-evaluate the benefit and all eligibility requirements before a late start. Skip after work starts or when the scheduled benefit has expired. Never replay older missed periods.
4. Claim the slot atomically by shared pool and intended workday. Refresh and recheck consent, schedule revision, and account. Commit the dispatching state before invoking a provider. Do not hold a database transaction during a CLI operation.
5. Retry only confirmed pre-send inspection failures within the deadline. On restart, reconcile unstarted claims. Mark an interrupted dispatch uncertain and suppress further sends for the slot. Remote execution cannot be guaranteed exactly once.
6. Keep different accounts independent. Reconcile a confirmed provider reset separately from request acceptance. Send state changes to Activity and the tray.

## Acceptance tests

- [ ] Race two loops for one slot and two aliases of the same account. Record at most one generation. A different pool can still run.
- [ ] Simulate sleep until 5 minutes late, 11 minutes late, and the next day. Recheck the first case. Skip expired slots in the other cases.
- [ ] Crash before dispatch, after process start, and after a response but before persistence. Verify that uncertain sends never repeat.
- [ ] Change time zone, edit the schedule, press Pause, disconnect the account, or start a manual session during preflight. Verify that a stale plan cannot send.
