# MMS-027 · Send one isolated OpenCode Go subscription request

**Milestone** First release

**Requires** [MMS-008](../02-providers/MMS-008-opencode-go.md), [MMS-014](MMS-014-eligibility.md)

[Ticket index and shared requirements](../README.md)

## Outcome

Only a verified Go subscription can receive one approved message. Keep sending locked until OpenCode permits it and the CLI can prove eligibility and isolation.

## Implementation

1. Check permission before running any command. Verify the CLI version, saved Go route, account, pool, limits and Use balance before launch. Never handle the key or call the usage API.
2. Pin a documented Go model. Reject Zen, other providers, environment credentials, custom endpoints and unknown settings. Never switch models on failure.
3. Check pure mode, permissions and JSON output against the supported CLI in an empty folder. Prevent plugins, instructions, tools, questions, sharing and background requests. Refuse if isolation cannot be established.
4. Use the shared runner with a deadline, bounded output and one message on stdin. Discard generated text. Count ambiguous outcomes as sent.
5. Leave acceptance unconfirmed without a reported reset. Never send again to confirm.

## Acceptance tests

- [x] Shipped permission runs no CLI. Clearing permission alone, missing Go, other routes, unknown billing and expired eligibility produce zero starts.
- [x] An eligible synthetic account receives exactly one isolated Go request. Errors, rate limits and interruption never cause an app retry.
- [x] Check instructions, plugins, MCP, tools, persistence and request counts against a loopback mock. Record any blockers to isolation.
- [x] Document an opt-in live check with the exact command and distinguish acceptance from confirmation.

## References

[CLI](https://opencode.ai/docs/cli/commands/) · [Go models and billing](https://opencode.ai/docs/console/go/) · [Terms](https://opencode.ai/legal/terms-of-service)

## Verification

Ubuntu 24.04 x64 with a fake CLI and clock, plus [OpenCode 1.19.6 on loopback](../../docs/providers/opencode-go.md#local-isolation-check). A normal isolated turn made one request. Tool requests and transport failures caused additional calls inside OpenCode. The [live check](../../docs/providers/opencode-live-start.md) is blocked. No subscription, managed system or native macOS or Windows CLI was tested.
