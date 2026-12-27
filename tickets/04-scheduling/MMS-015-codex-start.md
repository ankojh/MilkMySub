# MMS-015 · Send one isolated Codex subscription request

**Milestone** First release

**Requires** [MMS-006](../02-providers/MMS-006-codex.md), [MMS-014](../04-scheduling/MMS-014-eligibility.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A supported Codex subscription can receive one short message without opening a project or changing user files.

## Implementation

1. Implement the bounded execution operation for the approved Codex CLI versions. Verify subscription identity and the selected route immediately before launch. Reuse the existing CLI sign-in. Never pass a key or change the user’s default configuration.
2. Evaluate `codex exec` with ephemeral execution, read-only sandbox, an empty working folder, and a Git repository check exemption. Verify each option against the tested CLI. Prevent inherited project instructions, tools, hooks, MCP integrations, and approvals from running. A read-only sandbox alone does not disable tools.
3. Use the isolated profile or execution controls supported by that version. If isolation or subscription-only billing cannot be established, return a documented limitation and leave automatic starts disabled.
4. Deliver the short message over stdin where supported. Set a time limit, cap output, discard model text, and parse only the fields needed for success. Do not resume an existing conversation.
5. Distinguish pre-launch failure, provider rejection, accepted request, and ambiguous termination. Request fresh limits after acceptance. Do not assume that a successful process started a new window.

## Acceptance tests

- [x] Capture the fake CLI arguments, environment names, and working directory. Assert a single invocation, no project access, no key injection, and no shell interpretation.
- [x] Test API credentials in the environment, a conflicting profile, unsupported flags, interaction prompts, throttling, and timeout after transmission.
- [x] Simulate a successful CLI exit with no new meter. Show an unconfirmed start and do not retry. The [Codex test](../../crates/providers/tests/codex.rs) checks one send. The [Activity test](../../src/Activity.test.tsx) checks that the reset shows “Not observed”.
- [x] Provide an opt-in live smoke procedure with the required subscription controls and a check for a reported reset. Keep it out of automatic CI. *[Written](../../docs/providers/codex-live-start.md), never run.*

## Reference

[OpenAI example of isolated Codex execution](https://developers.openai.com/cookbook/examples/codex/iterating-development-workflows-with-codex)
