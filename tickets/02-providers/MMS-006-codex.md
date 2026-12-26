# MMS-006 · Read Codex subscription details and usage limits

**Milestone** First release

**Requires** [MMS-005](../01-foundation/MMS-005-capability-audit.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A user who has signed in to Codex can see the available plan, usage meters, and reset times without a second login.

## Implementation

1. Run the selected Codex CLI in app-server stdio mode. Implement the documented initialize and initialized exchange. Correlate request IDs and handle notifications separately. Close the child on cancellation and app exit.
2. Call `account/read` with `refreshToken: false`. Map the account type and plan when present. Distinguish ChatGPT from API key, Bedrock, and other authentication modes. Treat a missing account as signed out.
3. Call `account/rateLimits/read`. Preserve the primary and secondary meters and per-limit groups when present. Convert `windowDurationMins` and Unix-second `resetsAt` values once. Identify shared entries before summing or displaying them.
4. Process `account/rateLimits/updated` and account changes. Discard late responses from the previous account. Respect throttling and reconnect with a bounded delay.
5. Use the compatibility report for window rules. A primary meter can have a duration other than five hours. Keep plan name and actual meter data separate. Never request an access token or start a turn during inspection.

## Acceptance tests

- [x] Replay an interleaved notification, an unknown JSON field, a server error, a child exit, and an incomplete message.
- [x] Map a fixture with 25 percent used in a 300-minute period and 80 percent used in a weekly period. Verify both reset instants.
- [x] Keep a weekly-only plan visible without a five-hour start option. Show signed-out and API-key states with the correct reason.
- [x] Verify that no thread, turn, or login starts during a refresh.

## References

[Codex app server](https://learn.chatgpt.com/docs/app-server) · [Account usage rules](https://help.openai.com/en/articles/20001516-managing-usage-with-gpt-6-astra-in-chatgpt-and-codex)
