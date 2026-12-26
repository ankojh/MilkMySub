# MMS-016 · Send one isolated Claude Code subscription request

**Milestone** First release

**Requires** [MMS-007](../02-providers/MMS-007-claude.md), [MMS-014](../04-scheduling/MMS-014-eligibility.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A supported Claude Code account can receive a short one-turn request without using an API key or continuing a project conversation.

## Implementation

1. Use `claude auth status` to confirm the same eligible account immediately before launch. Verify which sign-in the installed version uses in print mode. Check extra usage and gateway settings through supported controls.
2. Evaluate `claude -p` with a one-turn limit, disabled tools, no session persistence, and machine-readable output. Confirm flags for each supported version. Check the authentication effects of minimal modes before using them.
3. Run from an empty temporary folder. Prevent project instructions, external tools, hooks, and interactive questions. If the CLI cannot isolate them with the correct subscription, return an unsupported result.
4. Send one message through the process runner. Parse a minimal result, including any documented usage information. Discard the model response. Never send another message to verify the reset.
5. Use the latest supported observation to confirm a window change. If a status line observation needs an interactive session, keep the result unconfirmed until the next valid sample.
6. Explain separately why a missing fresh usage source, paid fallback, or an incompatible CLI prevents an automatic start.

## Acceptance tests

- [x] A fixture with subscription sign-in, verified isolation, and fresh eligibility receives exactly one turn. A fixture with an API key, unknown billing mode, or a gateway receives none.
- [x] Test a signed-out response, an inaccessible usage source, a rate limit, an unsupported flag, and an interrupted turn. None can cause a second generation.
- [x] Prove that a configured fixture hook and a test MCP server never run. Verify no existing session or settings file changes.
- [x] Document an opt-in real-account check and the expected difference between request acceptance and a confirmed reset.

## References

[Claude CLI options](https://code.claude.com/docs/en/cli-reference) · [Claude subscription and API billing](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan)

## Verification

Ubuntu 24.04 x64, fake accounts and clock, plus Claude Code 2.1.358 against a local mock with dummy credentials. See [isolation and retry observations](../../docs/providers/claude-code.md#local-isolation-check) and the [unrun live procedure](../../docs/providers/claude-live-start.md). The CLI adds first-run metadata to its internal state file. Subscription billing, managed policy and a real reset remain unverified. Automatic sending stays locked.
