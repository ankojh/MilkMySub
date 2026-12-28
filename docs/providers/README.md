# Provider compatibility

What each provider CLI lets this app read, and whether the app may start a usage period on its own. Every source was read on 2026-12-26, unless a section gives another date. Nothing here was verified with a signed-in account, except Claude Code's `/usage` command on 2026-12-27.

**No provider is cleared for automatic starts.** The app can still show usage where it is reported, plan a day, and remind the user to send the first message.

| Provider and plan | Automatic start | Main reason |
| --- | --- | --- |
| Claude Code, Pro, Max, Ultra | **No-go** | [Anthropic does not permit](claude-code.md#automatic-starts) other apps to send requests through a subscription. |
| Claude Code, verified Ultra account | **No-go** | The same, and it has no five-hour limit to start. |
| Codex, Plus and Business Standard | **Unknown, so off** | [Two questions are open](codex.md#automatic-starts): permission, and proof that no period is running. |
| Codex, Pro 100/200/500 and Business Premium | **No-go** | Weekly limit only. There is no five-hour period to start. |
| Codex, other ChatGPT plans | **Unknown, so off** | Their period rules were not established. |
| OpenCode Go, Go Plus, Go Teams | **No-go** | [The CLI does not report](opencode-go.md#automatic-starts) membership, limits or paid fallback. |
| Any provider with an API key or cloud account | **No-go** | Metered. Each request costs money and there is no period to start. |

The app keeps two answers apart. The permission is one constant per provider in [permission.rs](../../crates/domain/src/permission.rs), and a test fails if one is cleared. The technical evidence is in [compatibility.rs](../../crates/providers/src/compatibility.rs) with the text shown to users, and a test fails if one becomes sufficient. A start [needs both](../../README.md#send-decision). With a CLI version other than the tested one, the app still tries the same read-only operations. It checks each answer strictly, shows what is valid with the note "Not tested with this version", and gives a reason for the rest. Automatic starts stay off for such a version, with or without permission.

## Matrix

| | Claude Code | Codex | OpenCode Go |
| --- | --- | --- | --- |
| Tested CLI version | 2.1.358 | 0.180.0 | 1.19.6 |
| Tested OS | Ubuntu 24.04 x64 | Ubuntu 24.04 x64 | Ubuntu 24.04 x64 |
| Login type | `claude auth status --json` ([details](claude-code.md#sign-in)) | App server `account/read` ([docs](https://developers.openai.com/codex/app-server)) | `opencode auth list`, text only ([docs](https://opencode.ai/docs/cli/)) |
| Plan source | Gap C1 | `planType` in `account/read` ([docs](https://developers.openai.com/codex/app-server)) | None in the CLI. Gap O1 |
| Limit source | `claude -p "/usage"` from 2.1.358 (display only; gap C2). Optional [status line](https://code.claude.com/docs/en/statusline) fallback in the desktop app. | App server `account/rateLimits/read` ([docs](https://developers.openai.com/codex/app-server)). Gap X1 | [Web endpoint](https://opencode.ai/docs/console/go/) that needs the Go key. Gap O2 |
| Five-hour period starts | [With the first message](https://support.claude.com/en/articles/11647753-how-do-usage-and-length-limits-work) | [With the first request after the last period ends](https://help.openai.com/en/articles/20001516-managing-usage-with-gpt-6-astra-in-chatgpt-and-codex) | [With the first use of the allowance](https://opencode.ai/docs/console/go/) |
| Unattended subscription request | [Not permitted for other apps](https://code.claude.com/docs/en/legal-and-compliance) | [Possible with the CLI](https://developers.openai.com/codex/noninteractive), permission unclear. Gap X2 | [Possible with the CLI](https://opencode.ai/docs/cli/), cannot be checked first |
| Test | `claude` checks and [fixtures](../../fixtures/providers/claude-code.json) | `codex` checks and [fixtures](../../fixtures/providers/codex.json) | `opencode` checks and [fixtures](../../fixtures/providers/opencode-go.json) |

macOS and Windows were not tested with real CLIs. Gaps are explained on each provider's page.

## Evidence

| Level | Meaning |
| --- | --- |
| Verified | Reproduced with the tested version. |
| Documented | Stated by the provider or its schema. Not seen with a real account. |
| Untested | Works with the tested version, tried with another one. Reading only. |
| Unknown | No sufficient evidence. Treated as unsupported. |
| Unavailable | The CLI has no such operation. |

| Provider | Discover | Sign-in and plan | Limits | Automatic start, technically | Permission | Still missing |
| --- | --- | --- | --- | --- | --- | --- |
| Claude Code | Verified | Documented | Verified (display only, from 2.1.358) | Unavailable | Not cleared | C2 for starts, C3, C7 for tasks |
| Codex | Verified | Documented | Documented | Unknown | Not cleared | X1, X3, X5 to X8, X9 for tasks |
| OpenCode Go | Verified | Verified for the list of providers. The subscription and plan are not reported | Unavailable | Unavailable | Not cleared | O1, O2, O3, O8 for tasks |

## Queued tasks

The app can run an approved [queued task](../../README.md#task-queue) only if documented options of the CLI limit what one task can use of the subscription. **No CLI has such a limit, so every task is blocked.** The time limit of the app does not count. It ends the CLI, but the provider can have used allowance before that. All sources were read on 2026-12-27.

| CLI | Documented option | Why it is not sufficient | Gap |
| --- | --- | --- | --- |
| Codex | [`features.rollout_budget.limit_tokens`](https://developers.openai.com/codex/config-reference) | It is under development and off by default. The limits for repeated requests apply only to a custom provider. | X9 |
| Claude Code | [`--max-budget-usd`](https://code.claude.com/docs/en/cli-reference), [`CLAUDE_CODE_MAX_OUTPUT_TOKENS`](https://code.claude.com/docs/en/env-vars) | The budget is an estimate in dollars on this computer. The CLI [checks it after each answer](https://code.claude.com/docs/en/agent-sdk/agent-loop#budget-headroom), so one answer can pass it. The token limit does not apply to all requests. | C7 |
| OpenCode | [`steps`](https://opencode.ai/docs/config/) | It limits the number of steps, not their use. [`run`](https://opencode.ai/docs/cli/) has no option for tokens or cost. | O8 |

A task also needs the permission for automatic requests and a [permission of its own](../../crates/domain/src/permission.rs). No provider has one of them.

## Repeat the check

Install the versions above anywhere, then pass their paths. Leave out any you do not have.

```sh
node scripts/check-provider-clis.mjs codex=/path/to/codex claude=/path/to/claude opencode=/path/to/opencode
cargo test -p mms-providers --test compatibility
```

The script gives each CLI an empty home folder and none of your environment, so it never sees your sign-in. It compares the signed-out answers with the fixtures. On Linux with `strace` it also refuses and counts every connection.

Result on 2026-12-26, signed out: all eight checks matched with every connection refused, so none of them needed a model request. Only the Codex app server tried to connect. It looks up `chatgpt.com` and `api.github.com` when it starts.

The app itself runs only `--version` during discovery. The [catalog tests](../../crates/providers/tests/catalog.rs) count each start of a fake CLI, which exits with an error for commands it does not know. To read Codex it sends only `initialize`, `account/read` and `account/rateLimits/read`, and the [Codex tests](../../crates/providers/tests/codex.rs) compare every message that a fake app server receives. The [start for Codex](codex.md#how-a-start-would-work) is built but locked, and the same tests run it with a fake CLI. To read Claude Code it runs `auth status --json` and, for a first-party subscription on version 2.1.358 or later, `-p "/usage"` with `--output-format json --safe-mode --strict-mcp-config --no-session-persistence`, and the [Claude Code tests](../../crates/providers/tests/claude.rs) check those calls and that older versions are never started with `-p`. To read OpenCode it runs only `auth list`, as JSON from version 2, which the [OpenCode tests](../../crates/providers/tests/opencode.rs) count as well. The [status line tests](../../src-tauri/tests/status_line.rs) run the helper as a real process behind a fake Claude Code.

**Not shown:** that reading Codex limits with a signed-in account makes no model request. The provider documents these reads separately from sending a message. Confirming it needs an authorized test account.

## Providers that the app does not support

These reports use documentation only. No CLI was run. All sources were read on 2026-12-27.

| CLI | Can the app read usage? | Period | Next step |
| --- | --- | --- | --- |
| [Cursor, now Grok Build](cursor.md) | No. Only in an interactive session or on the web. | Weekly or monthly | Wait for a command that reports usage. |
| [GitHub Copilot](copilot.md) | Yes, through an experimental interface. | Monthly | Decide on the [proposal](copilot-proposal.md). |
| [Gemini CLI](gemini-cli.md) | No. Only in an interactive session. | Daily | Assess Antigravity CLI instead. |

None of them has a five-hour period, so the app could not start one early. [Add a provider](adding-a-provider.md) explains the steps and has an example.

## If a capability is missing

| Case | What the user can do |
| --- | --- |
| CLI not found | Install it, or choose its path. |
| Version not tested | Nothing, as long as values appear. For a missing value, use the provider's own usage page. |
| Signed out | Sign in with the CLI's own command. The app never asks for a key or token. |
| No limits reported | Claude Code: update to 2.1.358 or later, or use the optional status line fallback in desktop Settings. Codex: Settings > Usage in ChatGPT. OpenCode Go: the Go page in its console. |
| No automatic start | Set a reminder and send the first message yourself. |

## Shared allowances

- Claude, Claude Code and Claude Desktop [draw from one limit](https://support.claude.com/en/articles/11647753-how-do-usage-and-length-limits-work).
- ChatGPT and Codex [share an allowance](https://help.openai.com/en/articles/20001625-understanding-chatgpt-and-codex-shared-usage-limits) on Plus with shared usage, Pro, and Business Standard and Premium. Instant text chats do not count.
- Go models [share one allowance](https://opencode.ai/docs/console/go/). On Go Teams each member has their own.
- OpenCode can hold keys and sign-ins for other providers. Whether such a sign-in uses an allowance another adapter tracks is not reported.

| Provider | Field that can identify the allowance |
| --- | --- |
| Codex | `accountId` in `account/rateLimits/read` together with `userId` in `account/read`. Both can be null. |
| Claude Code | None confirmed. Limits stay unresolved and are deleted when the [sign-in changes](claude-code.md#which-sign-in-a-limit-belongs-to). |
| OpenCode Go | None in the CLI. |

Email addresses, workspace names and plan names never merge two subscriptions. Without a stable field the pool stays unresolved until the user links it. The app can link only Claude Code limits. Without `accountId`, unresolved Codex limits would keep the same local ID after an account change, so a link could join two accounts. One person can hold a personal and a workspace plan under the same address.

## Tests with a real account

Only Claude Code's `/usage` read was tried on a signed-in Pro account. Any other read-only trial needs an account whose owner agreed to it. Record only which fields were present, never their values. Any test that sends a message uses allowance and may cost money, so it stays opt-in, separate from this check and out of CI. For Codex there is a [procedure](codex-live-start.md).
