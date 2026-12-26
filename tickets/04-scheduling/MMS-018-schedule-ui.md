# MMS-018 · Edit schedules and preview the next workday

**Milestone** First release

**Requires** [MMS-010](../03-desktop/MMS-010-setup.md), [MMS-011](../03-desktop/MMS-011-overview.md), [MMS-014](../04-scheduling/MMS-014-eligibility.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A user can understand when a message will be sent, which account it will use, and why it can help.

## Implementation

1. Add workdays, start and end times, optional breaks, local or named time zone, and date exceptions. Support an overnight shift. Show validation errors beside each input.
2. Offer automatic and manual first-request times. Ask for the usual time to reach the limit in automatic mode until a reliable estimate is available. Use a short default message such as `hi`. Allow a single line of up to 120 characters and warn against secrets.
3. Let users select eligible accounts and set a reserve for longer periods. Group shared pools so they cannot receive duplicate starts. Display the reason and a reminder option for unsupported accounts.
4. Use the Rust planner to show regular and scheduled timelines, estimated waiting time, and the next seven work dates. Label every estimate. Show the actual reset when available. Provide a dry run that performs no model call.
5. Before enabling, summarize the account, message, local time zone, possible allowance cost, and missed-run policy. Require explicit confirmation. Save the complete schedule and revision atomically. Recompute immediately after edits.
6. Provide Pause, Resume, Disable, and Skip next request. Show the next eligible date after each change. Use the same state for the tray and the window.

## Acceptance tests

- [x] Configure Monday to Friday from 09:00 to 18:00. With a three-hour usage estimate, show the 07:00 candidate and one hour of estimated savings.
- [x] Test invalid times, overlapping breaks, excluded days, overnight schedules, previous-day starts, and a daylight saving transition.
- [x] Cancel an edit and verify that the saved schedule is unchanged. Preview and saving a disabled schedule must make zero model calls.
- [x] Verify that a shared pool has one schedule, and that a plan without a five-hour limit cannot enable a five-hour start.
