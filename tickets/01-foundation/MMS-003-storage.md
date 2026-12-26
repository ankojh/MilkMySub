# MMS-003 · Store settings, usage samples, and scheduled actions locally

**Milestone** First release

**Requires** [MMS-002](../01-foundation/MMS-002-contracts.md)

[Ticket index and shared requirements](../README.md)

## Outcome

Settings survive a restart. A user can delete local data. The scheduler can detect a previous attempt after a crash.

## Implementation

1. Use SQLite in the OS application data directory. Apply transactional schema migrations at startup. Enable foreign keys and a bounded busy timeout. Keep a newer unsupported database intact.
2. Create tables for installations, accounts, pools, observations, preferences, work schedules, and attempts. Store UTC instants and preserve the selected time zone for schedules. Index recent samples by pool and time.
3. Provide an atomic claim operation with a unique key on pool, action kind, and scheduled slot. Store the schedule revision, intended work date, and reason separately. Add a query for overlapping prior starts when a revision changes.
4. Use a small state machine for claimed, dispatching, accepted, skipped, failed, and uncertain attempts. Preserve the transition times and a reason code. Separate the attempt ledger from optional usage history.
5. Keep only normalized data. Never persist CLI output, credentials, transcripts, or project contents. Store user-defined messages separately from activity. Protect local data with user-only access where the OS permits.
6. Default to 30 days of samples. Add bounded cleanup, clear-history, and reset controls. Preserve current duplicate protection when clearing history. Disable scheduling before a full reset.

## Acceptance tests

- [ ] Migrate an earlier fixture twice and compare the result. A failed migration must roll back without losing settings.
- [ ] Race two database connections for one slot. Only one claim can succeed. Reopen the database and repeat the claim.
- [ ] Test a disk-full error, a locked file, and a database from a newer release. Block sends if the ledger is unavailable.
- [ ] Clear samples for one provider. Verify that other providers and active claims remain intact. Search database fixtures for secret markers.
