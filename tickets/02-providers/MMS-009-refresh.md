# MMS-009 · Coordinate provider refreshes and account changes

**Milestone** First release

**Requires** [MMS-003](../01-foundation/MMS-003-storage.md), [MMS-004](../01-foundation/MMS-004-cli-runtime.md)

[Ticket index and shared requirements](../README.md)

## Outcome

The UI and scheduler read the same subscription data. A slow or unavailable provider does not delay other providers.

## Implementation

1. Create one Rust service that accepts registered adapters. Build it against the fake adapter first. Register available implementations in the desktop host. Return cached data immediately with observation times.
2. Coalesce simultaneous refreshes per installation and account. Limit concurrency across providers. Use a five-minute default while the app is active. Respect provider retry intervals and add bounded backoff. Stop periodic work for disabled providers and passive data sources.
3. Refresh on explicit user action, account change, and resume. Expose a stricter preflight request for the scheduler. A passive source must report its true age even after a manual refresh.
4. Match a pool only with verified provider identifiers or an explicit user link. Flag potential duplicates with an unresolved identity. Hold automation for those entries. Handle relinking without transferring old history or automatic consent.
5. Publish versioned events after storage succeeds. Keep the latest good sample when offline. Include a stale flag and reason. Prevent an older result from overwriting a newer one.

## Acceptance tests

- [ ] Submit ten concurrent refreshes for the same account. The fake adapter must receive one call. A hung adapter must not block another account.
- [ ] Advance the fake clock through backoff, a provider retry instruction, offline mode, resume, and recovery.
- [ ] Log out while a refresh is pending. The old result must be discarded. New account data must require new scheduling consent.
- [ ] A successful refresh with missing fields must not inherit a usable balance from an older snapshot.
