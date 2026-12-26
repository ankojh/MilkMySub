# MMS-019 · Explain scheduled actions and send useful notifications

**Milestone** First release

**Requires** [MMS-017](../04-scheduling/MMS-017-dispatcher.md), [MMS-018](../04-scheduling/MMS-018-schedule-ui.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A user can answer why a request ran, why it did not run, and what to do next.

## Implementation

1. Create an Activity view from the attempt ledger. Show scheduled and actual time, masked provider label, account alias, outcome, reason, and observed next reset when available. Filter by provider, date, and result.
2. Distinguish skipped, blocked, accepted, confirmed, uncertain, and failed outcomes. Explain an uncertain dispatch without offering a blind retry. Show the next scheduled opportunity.
3. Offer optional native reminders for upcoming resets, manual starts, expired sign-in, and blocked schedules. Request permission only after opt-in. Deduplicate by event and pool. Support quiet hours and a private notification format.
4. Provide a local diagnostics preview with OS, app version, CLI versions, capability flags, and error categories. Export only after explicit action. Exclude raw output, command arguments, prompts, paths, account identifiers, and secrets.
5. Link to settings for recovery, history retention, and clearing data. Show a message inside the app when system notifications are unavailable.

## Acceptance tests

- [ ] Run a fixture day with successful, skipped, and interrupted requests. Match every entry to the ledger and verify local timestamps.
- [ ] Deny notification permission, cross midnight in quiet hours, and restart the app. No duplicate notification can appear.
- [ ] Test the exported report and notification text with seeded email, path, prompt, and secret markers. None may appear.
- [ ] Disable notifications and verify that schedules continue and Activity remains available.
