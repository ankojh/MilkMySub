# MMS-011 · Show live allowances and reset times in one window

**Milestone** First release

**Requires** [MMS-009](../02-providers/MMS-009-refresh.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A user can see which provider has capacity, when the next reset occurs, and how reliable each value is.

## Implementation

1. Build provider rows with account label, plan, source, and last successful update. Group meters by billing pool. Distinguish shared limits from model-specific limits.
2. Use a consistent percentage-used scale and show remaining capacity in the details. Display the local reset date and time with a countdown. Label fixed, rolling, and first-use rules. Show the time zone in details.
3. Update countdowns from the clock without polling providers every second. At expiry, request a refresh and show a pending state. Never set a balance to full from a timer alone.
4. Add refresh, retry, manage account, and hide controls. Explain stale data and unsupported fields next to the value. Keep failures local to their provider rows.
5. Support dark and light themes, screen readers, reduced motion, long account names, small windows, and 200 percent text size. Use words and icons as well as color.

## Acceptance tests

- [x] Render synthetic accounts at 0, 99, and 100 percent. Verify correct remaining values and text alternatives. Unknown must not render as zero.
- [x] Check a reset across local midnight and a daylight saving change. Verify that an expired sample stays pending until a new observation arrives.
- [x] Test an account with a full short-term meter and an exhausted weekly allowance. The row must explain which limit blocks use.
- [x] Capture narrow and wide views in both themes. Check keyboard navigation and focus after an update.

Verified with synthetic subscriptions in Vitest and Chromium on Ubuntu 24.04. The clock tests cover Tokyo midnight and both New York daylight saving transitions. Captured 520 × 420 and 1100 × 840 viewports in both themes with simulated desktop IPC. Tab and Enter refreshed a reading while retaining visible focus. At 200% text with an unbroken long account name, the page fit horizontally. Native screen reader output and live accounts were not tested.
