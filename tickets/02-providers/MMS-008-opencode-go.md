# MMS-008 · Separate OpenCode Go subscriptions from other OpenCode providers

**Milestone** First release, Go compatibility

**Requires** [MMS-005](../01-foundation/MMS-005-capability-audit.md)

[Ticket index and shared requirements](../README.md)

## Outcome

The app can identify an OpenCode installation without assuming that every OpenCode user has a Go subscription.

## Implementation

1. Use the supported authentication listing command for the installed version. Prefer structured output. Treat the provider list as evidence of configuration only. Do not open the credential file.
2. Check for a documented CLI operation that returns Go plan and usage details. Use it only when the active subscription and account are clear. Do not add a separate API key form or forward credentials to a new service.
3. If only a provider API supplies the information, display the verified CLI fields and label the remaining fields unavailable. Document the gap and leave automated Go starts off. Never infer a subscription allowance from session cost or token counts.
4. When supported, map rolling, weekly, and monthly values and ISO reset times. Verify the documented first-use behavior. Before first use the reported rolling reset can move with the current time.
5. Keep Go separate from Zen and third-party logins. If a CLI uses an account that another adapter tracks, use the shared pool contract. Detect unknown extra usage settings and report their effect on automation.

## Acceptance tests

- [ ] Test OpenCode with no login, only a third-party provider, Go, Go Teams, and a configured provider with no confirmed plan.
  Tested with a fake CLI. Missing: a real saved login. Only keys from the environment were seen in the real list, and the layout of a saved one is assumed. The CLI lists Go and Go Teams the same way.
- [x] A CLI with no usage operation still appears in the UI. No request uses a copied secret or an undocumented endpoint.
- [x] Map a synthetic three-meter response and verify that a moving reset timestamp alone cannot trigger a scheduled action.
- [x] Verify that shared coverage cannot produce two scheduled requests for the same subscription.

## References

[OpenCode CLI](https://opencode.ai/docs/cli/commands/) · [Go usage and extra charges](https://opencode.ai/docs/console/go/)
