# MMS-007 · Read Claude Code account data and usage observations

**Milestone** First release

**Requires** [MMS-005](../01-foundation/MMS-005-capability-audit.md)

[Ticket index and shared requirements](../README.md)

## Outcome

Claude Code users can see their subscription status. They can tell when the CLI last supplied each limit.

## Implementation

1. Use `claude auth status` in JSON mode. Handle the signed-out exit code. Map supported login and subscription fields. Treat API keys, gateways, and unverified billing routes separately.
2. Prefer a documented read-only usage command if the tested CLI supplies one. Otherwise support the Claude Code status line data from an existing interactive session. Never start a model turn to populate a meter.
3. For the status line path, provide an optional Rust helper that accepts JSON on stdin. Extract only `rate_limits.five_hour` and `rate_limits.seven_day` values. Validate `used_percentage` and `resets_at`. Discard all other session data immediately.
4. Offer explicit setup, preview, and removal instructions for the helper. Preserve existing status line behavior. Never overwrite an existing command silently. Support a manual setup when the settings are managed or another tool owns them.
5. Verify account association before using an observation. Invalidate observations after a login change. When the CLI omits a limit or the last sample expires, explain how to obtain an update. Never present the absence of a field as a new period.

## Acceptance tests

- [ ] Test logged-out, subscription, API-key, gateway, and unknown JSON variants. No account should require a copied token.
- [ ] Feed a fixture with both limits, one with only weekly data, and one with no rate_limits field. Expired data must become stale.
- [ ] Verify that a pre-existing status line still produces its original text. Test removal after the user edits their settings.
- [ ] Verify no transcript path, workspace path, or unrelated input values reach storage or diagnostics. A sample from account A must never appear for B.

## References

[Claude CLI reference](https://code.claude.com/docs/en/cli-reference) · [Status line fields](https://code.claude.com/docs/en/statusline) · [Session rules](https://support.claude.com/en/articles/11647753-how-do-usage-and-length-limits-work)
