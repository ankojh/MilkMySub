# Gemini CLI

From documentation and the public repository only. No CLI was run and no account was used. Sources read on 2026-12-27.

**Not viable.** The CLI has no documented way to read the quota without an interactive session. It also no longer serves personal subscriptions. Since 18 June 2026, free access and Google AI Pro and Ultra [use Antigravity CLI](https://developers.googleblog.com/an-important-update-transitioning-gemini-cli-to-antigravity-cli/). Gemini CLI [remains](https://github.com/google-gemini/gemini-cli) for Gemini Code Assist Standard and Enterprise, and for paid API and Vertex keys.

## Fields

| Field | Status | Evidence |
| --- | --- | --- |
| Install path | Supported | [npm, Homebrew, MacPorts or conda](https://github.com/google-gemini/gemini-cli#-installation). The command is `gemini`. It has no fixed folder of its own. |
| Version | Supported | `gemini --version`. The [latest stable release](https://github.com/google-gemini/gemini-cli/releases) is 0.74.1 of 17 December 2026. It needs Node.js 20 or later. |
| Login methods | Supported | [Google account, Gemini API key or Vertex AI](https://geminicli.com/docs/get-started/authentication/). |
| Login state and type | Unavailable | Only `/about` and `/auth` in an [interactive session](https://geminicli.com/docs/reference/commands/). |
| Plan | Unavailable | No command that a program can use. |
| Percentage used, reset time | Unavailable | Only `/stats` in an [interactive session](https://geminicli.com/docs/reference/commands/). |
| Account or project ID | Unavailable | No command that a program can use. |
| Extra usage | Unavailable | The setting [`billing.overageStrategy`](https://geminicli.com/docs/reference/configuration/) controls AI credits. No command reports the effect. |

## Plan rules and account scope

- [Standard has 1,500 requests per day for each user, and Enterprise has 2,000](https://docs.cloud.google.com/gemini/docs/quotas). There are also limits per minute.
- Agent mode and Gemini CLI share this quota. One prompt can make more than one request.
- There is no five-hour period. The page does not say at what time this daily quota resets.
- API and Vertex keys are paid by use. They have no subscription period.
- The [plan page of the CLI](https://geminicli.com/plans/) still lists the personal plans. It contradicts the README and the announcement. This report follows those two.

## Local statistics

`/stats` shows the tokens of the session. `gemini -p` with JSON output also gives token counts, but it sends a prompt. These values are local. They are not the quota of the plan.

## Three questions

| Question | Answer |
| --- | --- |
| Can the CLI identify paid usage? | **No.** The login type decides who pays, and no command reports it. |
| Can it show that no period runs? | **No.** The quota is daily, and its state is not reported. |
| Can it run an approved isolated request? | **Not proven.** [`gemini -p`](https://geminicli.com/docs/cli/headless/) runs one prompt. No page promises one model request only. |

The [terms page](https://github.com/google-gemini/gemini-cli/blob/main/docs/resources/tos-privacy.md) says that other software must not use the service through the login of Gemini CLI. So the app must never use that login itself.

## Unavailable operations

Read the login, plan, quota or project. Prove that a subscription pays. Start a five-hour period.

## Not read

The page with the latest changes in the repository returned error 503.

## Recommended next step

Do not build an adapter for Gemini CLI. **Assess Antigravity CLI (`agy`) in a ticket of its own.** It serves the personal plans now:

- [`agy usage --json`](https://antigravity.google/docs/cli/commands/usage/) reports each limit, what is left and the reset, without an interactive session.
- It documents a [five-hour limit and a weekly limit](https://antigravity.google/docs/plans).

What starts its five-hour period, the shape of the JSON and the permission for other apps are not established. Its [terms](https://antigravity.google/terms/) do not permit other software to use its login directly.
