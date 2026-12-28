# OpenCode Go

Tested with 1.19.6 on Ubuntu 24.04 x64, without a saved login. Sources read on 2026-12-26.

## Automatic starts

**No-go for Go, Go Plus and Go Teams.** The CLI does not report whether Go is active (O1), how much is left (O2), or whether paid balance is used after a limit (O3). Without those the app could send a request that costs money or starts nothing.

Permission is also doubtful:

- The [terms](https://opencode.ai/legal/terms-of-service) bar "any processes that run or are activated while you are not logged into the Services". How that applies to a local scheduler is unclear.
- Go is [designed for coding agents](https://opencode.ai/docs/console/go/), and clients should "send typical coding agent traffic". A message sent only to start a period is not that.

In favor, `opencode run` is [designed for scripts and CI jobs](https://opencode.ai/docs/cli/).

**To unblock:** a CLI operation that reports membership, limits and the balance setting, a guaranteed single isolated request and an answer from OpenCode on the terms.

## Commands

| Command | Effect |
| --- | --- |
| `opencode --version`, `opencode auth list` | Read local state. Without a login the list still exits with 0. It creates OpenCode's own database and log if they are missing. |
| `opencode stats` | Local token and cost totals. Not a subscription allowance. |
| `opencode run` | Sends a request. Never run by the app. |
| `opencode auth login` and `logout` | Change the sign-in. Never run by the app. |

## Sign-in

`opencode auth list` prints styled text. The [CLI reference](https://opencode.ai/docs/cli/commands/) describes `--format json`, but 1.19.6, the latest release on that date, rejects it, and the reference does not show its shape. So the app reads the text (gap O4).

**A listed "OpenCode Go" does not prove a subscription.** One made-up `OPENCODE_API_KEY` lists both "OpenCode Go" and "OpenCode". On Go Teams a member also uses [a personal API key](https://opencode.ai/docs/console/go/), so the list cannot tell the plans apart.

## How the app reads it

Unless disconnected, this provider is checked when you open setup or Settings and again as soon as the window regains focus. You can also check manually. Connected providers [refresh](../architecture.md#refreshing) on launch and wake.

The app lists providers with `opencode auth list`. It never opens the credential file.

From version 2 it runs `opencode auth list --format json --standalone`. Seen with 2.2.7 on macOS, signed in with a Go key: the plain list has another layout, and without `--standalone` the command leaves a background server running. The app uses the ID and name of each provider and whether it has a connection. It drops the credential's ID, label and method. Version 2 can only be read. A start still needs the tested version.

- **Shown:** the names of saved providers, with Go, OpenCode Zen (listed as "OpenCode") and other providers kept apart. The file's location and the kind of login are dropped.
- **Checked in version 1:** each block of the list ends with a count. The login kind must follow each name in another text style, so that it is never taken for part of the name. If the count or the layout does not match, the app says that it cannot read the answer.
- **Not seen:** keys set only as environment variables. The app starts every CLI without them.
- **Not reported:** subscription, plan, limits and Use balance. The app shows them as unavailable and never estimates them from `opencode stats`.

No account or allowance is reported, so nothing read here can be scheduled. OpenAI [can be signed in with ChatGPT](https://opencode.ai/docs/providers/) in OpenCode and then may use the same allowance as Codex. The app reads that allowance only from Codex. If two providers ever report the same confirmed account and allowance, they share one pool, and the ledger accepts one start for it.

## Limits

The [Go page](https://opencode.ai/docs/console/go/) documents `GET https://opencode.ai/inference/go/v1/usage`. It needs the user's Go key. This app does not read, copy or ask for keys, so it does not call it. `go_meters` in [opencode.rs](../../crates/providers/src/opencode.rs) maps its documented answer, but only tests call it. It is there in case the CLI offers the same data later.

| Field | Meaning |
| --- | --- |
| `rolling`, `weekly`, `monthly` | The three limits. The weekly one resets on Monday at 00:00 UTC, the monthly one with the billing cycle. |
| `percent` | Whole number from 0 to 100. |
| `resetsAt` | ISO 8601. **Before a period starts, `rolling` always shows five hours from now**, so a reset time that moves suggests that nothing has started. The app never treats that as proof. |
| `status` | `ok` or `rate-limited`. |

Status 401 means no valid key. Status 403 with `EntitlementError` means no active Go subscription.

## What can cost money or run other code

- **Use balance** [pays for usage past the limits](https://opencode.ai/docs/console/go/) from the prepaid balance. Go Teams starts with it on.
- **Another provider** can be the default model, so a request may not use Go at all.
- **Plugins** run unless `--pure` is given.

## Gaps

| ID | Gap | Needed |
| --- | --- | --- |
| O1 | Whether Go is active, and which plan | A CLI operation |
| O2 | Limits and reset times without handling the key | A CLI operation |
| O3 | Whether Use balance is on | A supported way to read the setting |
| O4 | How a saved login is listed. Only keys from the environment were seen. | A signed-in installation, or the documented JSON |
| O5 | One CLI run can make hundreds of model requests | A supported one-request limit covering retries, tools and background work |
| O6 | Remote and managed policy, package installation and sign-in under isolation | Proof that isolation holds without changing accounts or running other code |
| O7 | Session storage and output on a real subscription | A supported persistence guarantee and stable result schema |
| O8 | No option of `run` limits what one [queued task](README.md#queued-tasks) can use | A supported limit for tokens or cost |

## Local isolation check

**Automatic sending stays locked.** Permission is checked before launching anything and again at process creation. Even with permission, the adapter lacks proof for O1–O3 and O5–O7. Only debug tests supply it. Use a reminder and send the first message yourself. The [live procedure](opencode-live-start.md) remains blocked.

The [Go example](https://opencode.ai/docs/console/go/) names `opencode-go/kimi-k3`. The app pins that name, supplies the title, passes the message on stdin and never attaches, resumes or selects a replacement. The ordinary model setting could point to another provider. A nonexistent Go model returned an error and made zero model calls. Once launched, even that result counts as possibly sent. Only a clean exit with one matching JSON start, text and stop sequence is accepted. Neither result confirms a reset. No retry or follow-up is allowed.

On Ubuntu 24.04 x64, 1.19.6 ran with an empty environment populated only for the probe, temporary home and XDG directories, a dummy key and the built-in Go provider redirected to a loopback mock through its provider options. Landlock restricted TCP connections to the mock port and a socket filter blocked other socket types. No real account or balance was used. The mock counted chat completions separately from package lookups.

| Run | Model requests | Observed |
| --- | ---: | --- |
| Ordinary JSON run | 2 | A background request and the prompt. Plugin, MCP and custom tool markers ran. User and parent AGENTS.md and a skill reached the model. With AGENTS.md absent, CLAUDE.md reached it too. |
| Pure mode with explicit title and deny-all permissions, original config | 1 | No plugin, but MCP ran and global AGENTS.md reached the model. |
| Private config alone with project config disabled | 1 | A separate MCP entry under ~/.opencode still ran. |
| Final isolation, normal reply | 1 | No markers, custom commands or tools in the request. No plugin, MCP or custom tool execution. |
| Server requested a shell tool anyway | 2 | No shell marker. The CLI continued despite the one-step setting. |
| HTTP 500 or HTTP 429 | 2 each | Stopped after eight seconds. |
| Empty event stream closed immediately | 429 | Stopped after eight seconds. An earlier ten-second trial with only the config folder isolated reached 573. |

The counts are observations, not upper bounds. No supported switch in [CLI help](https://opencode.ai/v1/docs/cli/) or the [configuration reference](https://opencode.ai/docs/config/) was found to prevent these repeats. With a local registry returning 404, even the isolated CLI attempted a plugin package lookup. Never rely on pure mode as a network sandbox.

### Start environment

The [runner](../../crates/providers/src/process.rs) uses a new empty folder. HOME and USERPROFILE point to a private home inside it, with separate XDG config, cache and state directories. The original data directory remains available to the CLI for its saved login. The app never opens the credential file. Only the mock supplied a provider override.

[START_ENV](../../crates/providers/src/opencode.rs) supplies inline config with build steps set to one, all permissions denied, sharing disabled and updates off. It disables project config, Claude Code integration, external skills, default plugins, model catalog fetches, automatic updates and compaction. No question tool was advertised. A normal run saved one session. With `OPENCODE_DB=:memory:` no database file appeared, though the CLI still wrote a log. The documented option selects a database path. There is no documented no-persistence flag.

The fixture checks both global and home settings. It accepts plain JSON with the schema, model, username, log level, update preference and manual or disabled sharing. A different default model, username and log level had no effect. Comments, unknown options, providers, gateways and credentials fail closed. The candidate route requires a single saved Go entry, no environment route and fresh proof for the scheduled pool. The saved entry format is still an assumption (O4).

A private home does not rule out [remote configuration or system policy](https://opencode.ai/v1/docs/config/), including /etc/opencode, macOS managed preferences and Windows policy. No real installation can supply the required proof today. Before any release decision, also check nonstandard XDG paths, changes between sign-in and launch, the actual billing route and policy on all three systems.
