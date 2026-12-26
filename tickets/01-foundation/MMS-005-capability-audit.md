# MMS-005 · Verify supported CLI operations and billing behavior

**Milestone** First release

**Requires** [MMS-004](../01-foundation/MMS-004-cli-runtime.md)

[Ticket index and shared requirements](../README.md)

## Outcome

Each adapter has a repeatable compatibility report. Agents know which fields and actions the installed provider CLI supports.

## Implementation

1. Create docs/providers with a versioned matrix for Claude Code, Codex, and OpenCode Go. Record OS, CLI version, login type, plan source, limit source, session start rule, and whether unattended subscription requests are supported.
2. Use official provider documentation and the installed CLI help. Separate commands that read state from commands that consume allowance. Check which CLI settings can cause paid fallback, hooks, or interactive prompts.
3. Capture small synthetic response fixtures and record their schema and provenance. Document missing fields, error codes, and unit conversions. Keep personal identifiers and real tokens out of the repository.
4. Define evidence for each capability. Mark a capability unknown until verified. Include a user-visible reason and a manual alternative when a provider lacks an interface.
5. Check whether different tools share a billing pool. Document which stable fields can identify that pool. Do not use an email address alone to merge subscriptions.
6. Record the result of a read-only trial when an authorized test account is available. Keep paid or allowance-consuming tests separate and opt-in.

## Acceptance tests

- [x] Each matrix row links to the provider documentation and a reproducible test or a named verification gap.
- [x] Reproduce signed-out, unsupported-version, partial-data, and metered-account cases with fixtures.
- [ ] Show that discovery and inspection perform no model request. Record how a user can recover when a CLI lacks a required capability. *Missing: shown for discovery and for signed-out inspection. Reading limits while signed in needs a trial with an authorized account. Recovery is recorded.*
- [x] Give a clear go or no-go result for automated starts per tested version and plan. Track blockers separately for each provider.
