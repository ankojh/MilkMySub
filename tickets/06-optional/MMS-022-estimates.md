# MMS-022 · Estimate time to exhaustion from local observations

**Milestone** After the first release

**Requires** [MMS-019](../04-scheduling/MMS-019-activity.md)

[Ticket index and shared requirements](../README.md)

## Outcome

The app can suggest a start time from past usage and explain the evidence behind that suggestion.

## Implementation

1. Add optional analysis of local usage samples by account, pool, model group, and workday. Use only the configured retention period. Exclude MilkMySub background jobs and isolate a plan or identity change.
2. Identify comparable sessions with a known start, a reliable exhausted state, and adequate observation coverage. Treat unobserved time and resets as gaps. Do not treat a small percentage change as evidence of continuous user activity.
3. Use a transparent baseline such as the median observed work minutes to exhaustion. Start with five comparable sessions and show the sample count, spread, date range, and exclusions. Allow a manual estimate when data is sparse.
4. Compare the suggested time against the current plan using the existing planner. Show a range for estimated savings. Require opt-in before replacing a manual value. Never alter account permissions based on history.
5. Allow the user to disable learning or clear history. Recompute on the next schedule preview without making a provider request.

## Acceptance tests

- [x] Backtest synthetic regular, irregular, sparse, and interrupted weeks. Avoid using later observations to predict an earlier day.
- [x] A new provider or changed plan must fall back to a manual estimate. A single unusually heavy day must not dominate the result.
- [x] Verify that the model excludes auxiliary tasks and that clearing observations removes the estimate.
- [x] Show the sample count and the reason for each recommendation. Suppress a recommendation with no expected benefit.
