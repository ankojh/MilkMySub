# Cursor (now Grok Build)

From documentation only. No CLI was run and no account was used. Sources read on 2026-12-27.

**Not viable now.** No documented command reports the plan, the limits or the account.

**The product changed.** [Cursor's changelog](https://cursor.com/changelog) says "Cursor is now Grok Build". The old CLI pages on cursor.com now go to [docs.grok.com](https://docs.grok.com/build/cli/reference), so they could not be read. This report covers the new `grok` CLI. It covers the old Cursor CLI only where a current source describes it.

## Fields

| Field | Status | Evidence |
| --- | --- | --- |
| Install path, `grok` | Supported | `~/.grok/bin/grok`, or below `GROK_HOME`. Links `grok` and `agent` in `~/.local/bin`. The [installer](https://x.ai/cli/unified/install.sh) shows this. |
| Install path, old CLI | Supported | `~/.local/bin/agent` and `cursor-agent`, which point to `~/.local/share/cursor-agent/versions/`. The [installer](https://cursor.com/install) shows this. |
| Version | Supported | `grok --version`. [Version 2.x](https://docs.grok.com/build/whats-new) is the new CLI. The [changelog](https://grok.com/product/build/changelog) lists 2.0.13 of 5 December 2026. The old installer still gives 2026.12.23-045d656. |
| Login methods | Supported | [Browser, device code, external provider or API key](https://docs.grok.com/build/enterprise#authentication). A key in the settings is used before the saved login. |
| Login state and type | Unavailable | The [command list](https://docs.grok.com/build/cli/reference) has no such command. `grok inspect` shows the configuration. |
| Plan | Unavailable | No command. |
| Percentage used, reset time | Unavailable | Only `/usage` in an [interactive session](https://docs.grok.com/build/modes-and-commands), and the [web page](https://grok.com/dashboard/usage). |
| Account or team ID | Unavailable | No command. |
| Extra usage on or off | Unavailable | Only on the web page. |

## Plan rules and account scope

| Plans | Limit | After the limit |
| --- | --- | --- |
| [X Subscription](https://docs.grok.com/x-subscription/usage-limits) | One **weekly** pool for xAI's own models. The Grok apps use the same pool. | Prepaid credits. Models from other companies use these credits from the first request. |
| [Old Cursor plans](https://docs.grok.com/build/agents-window/account/pricing/legacy-cursor-plans) | Two **monthly** pools that reset with the billing cycle. | On-demand usage, billed later. It is off by default for one person and on for teams. |

There is no five-hour period. What starts the weekly period is not documented. Each team seat has its own pool. The team shares the prepaid balance.

## Local statistics

The [status line](https://docs.grok.com/build/features/status-line) can show the cost of the current process and how full the context is. These values are local. They are not the allowance of the plan.

## Three questions

| Question | Answer |
| --- | --- |
| Can the CLI identify paid usage? | **No.** No command shows if a request uses the pool, credits or an API key. |
| Can it show that no period runs? | **No.** |
| Can it run an approved isolated request? | **Not proven.** [`grok -p`](https://docs.grok.com/build/cli/headless-scripting) has options for the tools and the number of turns. It saves each run as a session. No page promises one request only, or full isolation. |

## Unavailable operations

Read the login, plan, limits or account. Prove that a subscription pays. Prove that no period runs. Start a five-hour period.

## Not read

- The [terms of service](https://x.ai/legal/terms-of-service) and the [use policy](https://x.ai/legal/acceptable-use-policy) of xAI returned error 403. So permission for other apps is unknown.
- The old CLI pages, as explained above.

## Recommended next step

Do not build an adapter. Read the [command list](https://docs.grok.com/build/cli/reference) again when a new version is released. Start a proposal when a command reports usage without a session, for example as JSON. Then add the provider as Grok Build with the command `grok`. Do not search for `agent`, because the name does not identify the program.
