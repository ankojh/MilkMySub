# MMS-013 · Calculate the best first request time for each workday

**Milestone** First release

**Requires** [MMS-002](../01-foundation/MMS-002-contracts.md)

[Ticket index and shared requirements](../README.md)

## Outcome

The same inputs give the same schedule preview on each OS. The user can compare an early start with ordinary use.

## Implementation

1. Implement a pure Rust planner. Inputs include workdays, start and end times, optional breaks, time zone, fixed or automatic start mode, window duration, confirmed start rule, and estimated minutes of active use per allowance.
2. Assign overnight shifts to the local date on which work starts. Support a start before midnight on the previous calendar day. Resolve local times with IANA rules. For a missing local time move to the next valid minute. For a repeated time use the first occurrence once. Display the adjustment.
3. For automatic mode, compare no early request with lead times in 15-minute steps shorter than one window. Simulate the partial first period and later periods. Only a qualifying request after expiry starts the next period. Pause consumption during breaks.
4. Minimize estimated blocked work minutes. Break ties in favor of the latest start. Prefer no request when there is no benefit. Accept a manual first-request time without inventing a usage rate. Reject a lead at least as long as the window.
5. Respect a known active window. A new request cannot move its reset. Return a reason when evidence is insufficient, the shift is excluded, or the rule is unsupported. Never generate a series of automatic five-hour pings.
6. Return candidate UTC time, local work date, comparison timeline, baseline wait, predicted wait, and assumptions. Separate predicted resets from observed provider reset times.

## Acceptance tests

- [x] For 09:00–18:00, a 300-minute window, and 180 minutes of use, verify 180 minutes of baseline wait. A 07:00 start gives 120 minutes of wait with resets at 12:00 and 17:00. Assume negligible first-message cost.
- [x] For a 09:00–17:00 shift with the same usage rate, verify that an early start cannot improve the total wait. Choose no automatic request.
- [x] Test a night shift, a skipped workday, a break across expiry, a half-hour time zone, both daylight saving transitions, and a weekly-only plan.
- [x] For generated inputs, verify that the automatic choice never predicts more wait than the baseline. The schedule must contain at most one initial request per workday and pool.

### Evidence

Synthetic data only, zero model requests expected and made: the crate cannot reach a provider. The tests are in [planner.rs](../../crates/scheduler/tests/planner.rs), the separate simulation in [brute/mod.rs](../../crates/scheduler/tests/brute/mod.rs).

- 4,000 generated days with a fixed seed cover five zones, both clock changes in New York, Berlin and Lord Howe, windows from 20 minutes to 8.5 hours and up to two breaks. The choice, both waiting times and the resolved local times match the simulation. `Plan` has room for one request only, and it covers one pool and one work date.
- Not measured: how well the user's estimate and the assumption of steady use fit a real day. Each plan lists its assumptions.
- Only two cases have a verified first-use rule today: Codex Plus and Claude Code, each at the tested CLI version ([provider report](../../docs/providers/README.md)). Everything else gets a reason instead of a suggestion.
