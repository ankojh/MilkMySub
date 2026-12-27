# GitHub Copilot CLI

From documentation and the public source of the SDK only. No CLI was run and no account was used. Sources read on 2026-12-27.

**Viable for reading only.** The CLI has a request for the allowance that needs no prompt. There is no five-hour period, so **automatic starts are a no-go**. See the [proposal](copilot-proposal.md).

## Fields

"SDK" is the [generated interface](https://github.com/microsoft/copilot-sdk/blob/main/nodejs/src/generated/rpc.ts) of the public Copilot SDK, which moved from GitHub to Microsoft. It marks these types as experimental.

| Field | Status | Evidence |
| --- | --- | --- |
| Install path | Supported | [npm, WinGet, Homebrew or a script](https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli). The script uses `/usr/local/bin` for root and `~/.local/bin` for others. The command is `copilot`. |
| Version | Supported | `copilot --version`. The [latest release](https://github.com/github/copilot-cli/releases) is 1.0.129 of 18 December 2026. No supported range is documented. |
| Login methods | Supported | [Browser or device code, tokens in the environment, the login of `gh`](https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/authenticate-copilot-cli). A user can also use an own model key or a Microsoft login. |
| Login state and type | Supported, experimental | `account.getCurrentAuth` in the SDK. No normal command reports it. |
| Plan | Supported, experimental | `copilotUser.copilot_plan` in the same answer. The examples are `individual`, `business` and `enterprise`, so it may not separate Pro from Max. |
| Percentage used | Supported | [`account.getQuota`](https://docs.github.com/en/copilot/how-tos/copilot-sdk/features/usage-and-billing) reports the percentage that remains, the included amount and the used amount. |
| Reset time | Supported | `resetDate` for each limit. It can be missing. |
| Period length | Unavailable in the release | SDK 2.0.16 has no such field. Its unreleased `main` branch adds [`windowDuration`](https://github.com/microsoft/copilot-sdk/blob/main/nodejs/src/generated/session-events.ts), for example `P1M`. |
| Extra usage | Supported | `overage` is the extra usage. `overageAllowedWithExhaustedQuota` shows if it is permitted. |
| Account | Supported, experimental | `host` and `login`. No stable ID for the person who pays was found. |
| Organization pool | Unknown | It is not documented if the answer shows the pool of the organization or the part of one user. |

GitHub documents `account.getQuota` as a request to the server process, without a session. That it sends no model request is likely, but not stated.

## Plan rules and account scope

- Plans include [AI credits for each month](https://docs.github.com/en/copilot/concepts/billing-and-usage/individuals/billing). They reset on the first day of the month at 00:00 UTC. Unused credits are lost.
- Pro has 1,500 credits, Pro+ 7,000 and Max 20,000. A part of this amount can change. Some yearly plans still count premium requests.
- Chat, the CLI, the cloud agent, Spaces, Spark and other agents use the same credits.
- In [Business and Enterprise](https://docs.github.com/en/copilot/concepts/billing-and-usage/organizations-and-enterprises/billing), all users share one pool. An administrator can set a budget for each user.
- The [changelog of the CLI](https://github.com/github/copilot-cli/blob/main/changelog.md) mentions weekly limits. The billing pages do not explain them.

## Local statistics

`/usage` shows totals for the session, and `session.usage.getMetrics` gives them to a program. They count only the work in this CLI. The allowance from `account.getQuota` comes from GitHub.

## Three questions

| Question | Answer |
| --- | --- |
| Can the CLI identify paid usage? | **Partly.** It reports extra usage and if it is permitted. A test with an account must confirm this. An own model key does not use the plan. |
| Can it show that no period runs? | **Not applicable.** The month is fixed. A request does not start it. |
| Can it run an approved isolated request? | **Not proven.** [`copilot -p`](https://docs.github.com/en/copilot/how-tos/copilot-cli/automate-copilot-cli/run-cli-programmatically) runs one prompt, and GitHub [describes its use with cron](https://docs.github.com/en/copilot/how-tos/copilot-cli/automate-copilot-cli/schedule-prompts). No page promises one model request only. The credit limit for a session is soft and at least 30 credits. |

## Unavailable operations

Start a period. Prove that one run makes one model request. Read the login, plan or limits with a normal command that prints JSON.

## Recommended next step

Approve or reject the [proposal](copilot-proposal.md). Its first step is a read-only trial with an account whose owner agrees.
