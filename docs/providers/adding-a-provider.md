# Add a provider

Start with a report like the ones for [Copilot](copilot.md) or [Codex](codex.md). Build an adapter only if a command reports the allowance without a prompt.

## Example

[monitor_only.rs](../../crates/providers/tests/monitor_only.rs) is a small adapter that only reads. Its provider is made up. It has a weekly and a monthly limit and no five-hour period. It shows these parts:

| Part | What is used again |
| --- | --- |
| Discovery | `Catalog` finds the CLI and reads its version. |
| Reading | `run` with `Operation::ReadAccount`, which can never send a message. The [answer](../../fixtures/providers/monitor-only-example.json) is checked strictly. |
| Contract | `check_read_only` in [testing.rs](../../crates/domain/src/testing.rs). Each adapter that only reads must pass it. |
| Refresh | `Refresher::new` gets the adapter in its list. Nothing else is registered. |
| Scheduler | It finds no short period and refuses the start, even with a made-up permission. |
| UI | [Overview.test.tsx](../../src/Overview.test.tsx) shows the [recorded result](../../fixtures/monitor-only-v1.json) with the normal components. |

The example is a test, so the app does not contain it. It **borrows the ID of Codex**, because a new ID would also appear in the app.

## Add a real provider

The list of IDs is closed. After you add one to `ProviderId`, the compiler shows most of these places:

1. [permission.rs](../../crates/domain/src/permission.rs): not cleared for starts and tasks.
2. [compatibility.rs](../../crates/providers/src/compatibility.rs): the evidence text, and no limit for tasks.
3. [search.rs](../../crates/providers/src/search.rs), [values.rs](../../crates/providers/src/values.rs): the command, its folders and the name for local IDs.
4. [catalog.rs](../../crates/providers/src/catalog.rs): the size of `probing`. **The compiler does not find this one.**
5. [decide.rs](../../crates/scheduler/src/decide.rs): the longer periods that the provider must report. This is one line in a table. The rules stay the same for all providers.
6. [remind.rs](../../crates/dispatch/src/remind.rs), [main.rs](../../src-tauri/src/main.rs): the name, and the adapter in the list.
7. [contracts.ts](../../src/contracts.ts), [names.ts](../../src/names.ts), [Setup.tsx](../../src/Setup.tsx): the ID, the name and the setup. **The Rust compiler does not find these.**

An adapter that only reads sets `execute` to false and returns `Unsupported`.
