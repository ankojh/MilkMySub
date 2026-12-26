# MMS-024 · Configure an optional queue for unused allowance

**Milestone** After the first release

**Requires** [MMS-019](../04-scheduling/MMS-019-activity.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A user can approve individual, low-risk background tasks and see exactly when they could run. This ticket adds preview only.

## Implementation

1. Add a separate feature switch that defaults to off. Give it separate consent from initial requests. Explain that a task consumes weekly or monthly allowance even near a short-term reset.
2. Support a queue of read-only tasks such as reviewing an approved diff, summarizing a local test report, or drafting a test plan. Require an explicit input selection, approved provider account, priority, time limit, and a bounded input size.
3. Keep inputs local until the user approves a specific provider and scope. Show a preview of the exact data to send. Exclude credentials, private paths, and unselected files. Invalidate consent when the input, account, or job changes.
4. Start with editable thresholds of less than 45 minutes to reset, more than 40 percent of short-term usage remaining, at least 20 idle minutes, and more than 30 percent of weekly allowance remaining. Apply other verified longer-term limits too.
5. Define a dry-run evaluator that returns the first eligible job and all blocking conditions. Require an active period, a safe completion margin, a known cost bound, an available idle signal, and a compatible provider. Never open a new period to clear the queue.
6. Provide reorder, pause, remove, cancel, and delete-result controls. Keep any user-approved input separate from general usage logs.

## Acceptance tests

- [ ] A fresh install has no jobs and no background permission. Enabling scheduled starts alone cannot enable queued work.
- [ ] Test the exact threshold boundaries, an unknown weekly budget, a missing idle signal, an input change, and an imminent reset.
- [ ] Reordering jobs changes the dry-run selection. Revoking access removes the job from the eligible set.
- [ ] Previewing a job never launches a model request, scans an unrelated folder, or changes a file.
