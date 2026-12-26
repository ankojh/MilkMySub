# MMS-023 · Suggest an available provider during a wait

**Milestone** After the first release

**Requires** [MMS-011](../03-desktop/MMS-011-overview.md), [MMS-014](../04-scheduling/MMS-014-eligibility.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A user can see another available subscription without sending any prompt or project data to it.

## Implementation

1. Filter enabled providers by freshness, billing mode, confirmed available capacity, reserve, account restrictions, and user preference. Exclude aliases of an exhausted pool.
2. Show the reason for a recommendation. Compare availability and reset timing. Percentages from two plans do not represent the same amount of work.
3. Offer a link to the selected provider’s setup or a user-initiated launch of its CLI if supported. Never transfer the current prompt, code, working folder, chat, or account details.
4. Refresh or withdraw the suggestion when its inputs expire. If none qualify, show the earliest confirmed reset. Allow the user to hide suggestions.

## Acceptance tests

- [ ] Test an available alternative, an account with stale data, a paid fallback, two aliases, and no remaining subscription.
- [ ] A provider at its weekly limit must remain excluded even if the short period is full.
- [ ] Inspect fake processes and network logs. Displaying recommendations must make zero generation requests and share no prompt data.
