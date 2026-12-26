# Codex

Tested with 0.180.0 on Ubuntu 24.04 x64, signed out. Sources read on 2026-12-26.

## Automatic starts

**Unknown for Plus and Business Standard, so off.** These have a five-hour limit, and ["your first request that uses the five-hour allowance after a period ends starts the next one"](https://help.openai.com/en/articles/20001516-managing-usage-with-gpt-6-astra-in-chatgpt-and-codex). Two things are missing:

1. **Permission (X2).** `codex exec` [reuses the saved sign-in](https://developers.openai.com/codex/noninteractive), and running it with a ChatGPT account is a [documented advanced path](https://developers.openai.com/codex/auth/ci-cd-auth) for "trusted private automation". But OpenAI recommends API keys for automation, and its [terms](https://openai.com/policies/row-terms-of-use/) forbid circumventing "any rate limits or restrictions". No page was found that covers another app starting a period on a schedule.
2. **Proof that no period is running (X1).** The app server has no field for it. Zero percent used or a past reset time is not proof.

**No-go for Pro 100/200/500 and Business Premium.** They have a weekly allowance with no five-hour limit, so an early message gains nothing.

**Unknown for the other plans.** Free, Go, Enterprise and Edu period rules were not established. Older Business Codex seats [use credits from the first request](https://help.openai.com/en/articles/12642688-chatgpt-rate-card-for-plus-pro-and-business).

**To unblock Plus and Business Standard:** an answer from OpenAI on X2, then a read-only trial for X1 and a way to rule out X3.

## Commands

| Command | Effect |
| --- | --- |
| `codex --version`, `codex login status` | Read local state. Signed out, the second exits with 1. |
| App server `account/read` with `refreshToken: false` | Reads the account. |
| App server `account/rateLimits/read` | Asks OpenAI for the limits. Needs a ChatGPT sign-in. |
| App server `turn/start`, `codex exec` | Uses the allowance. Never run by the app. |
| App server `account/rateLimitResetCredit/consume` | Spends a reset credit. Never run by the app. |
| App server `account/sendAddCreditsNudgeEmail` | Sends an email. Never run by the app. |

The [app server](https://developers.openai.com/codex/app-server) is meant for "deep integration inside your own product". The CLI help still marks it experimental, so check it again with each version. Starting it contacts `chatgpt.com` and `api.github.com`, even signed out.

## How the app reads it

Unless disconnected, this provider is checked when you open setup or Settings and again as soon as the window regains focus. You can also check manually. Connected providers [refresh](../../README.md#refreshing) on launch and wake.

The [adapter](../../crates/providers/src/codex.rs) starts an app server for each check or [refresh](../../README.md#refreshing) and ends it afterwards, also when the app closes.

- It asks for limits only with a ChatGPT sign-in, and refuses anything the server asks of it, such as tokens or approvals.
- After an exit, an incomplete message or an overload error it tries twice more, 0.25 and 1 second later. A whole check may take 30 seconds.
- If the account changes during a check, it drops the answers and reads again. After a limits update it reads the limits again, because the update carries only some fields.
- Each value is checked alone. A percentage over 100 or a reset time beyond the period is reported as unverified, and the others stay visible.
- `accountId` and `userId` together identify an allowance. If one is missing, or `accountId` keeps differing from `workspaceRouting.chatgptAccountId`, the limits stay visible and the allowance unidentified (X4).
- When the limits fail, Codex may not name the account. If the label or plan then differs from the last result, the app drops the old limits. If both are equal, it can't see a switch to another account, and keeps the old limits marked as stale. They never allow an automatic start.
- The app keeps only IDs derived from these identifiers, and a masked email address if there is no workspace name.
- A period counts as starting with the first request only for the five-hour limit on Plus with the tested version. Every other rule is unknown.

## Fields

Print the schema of an installed version with `codex app-server generate-json-schema --out <folder>`.

| Field | Meaning |
| --- | --- |
| `account.type` | `chatgpt`, `apiKey`, `amazonBedrock` or `gcp`. A null account means signed out. |
| `usedPercent` | Whole number. The only required field of a window. |
| `windowDurationMins` | Minutes, can be null. Multiply by 60. The primary window is not always five hours. |
| `resetsAt` | Unix seconds, can be null. |
| `rateLimitsByLimitId` | Limits by group. `rateLimits` repeats one of them, so do not add them up. |
| `ordinaryUsageAllowed` | Null means unavailable. The schema says not to infer recovery from percentages or reset times. |
| `accountId` | Can be null. |
| `credits` | `hasCredits`, `unlimited` and `balance`. |

Asking for limits while signed out returns error `-32600`, "codex account authentication required to read rate limits".

## What can cost money or run other code

- **Credits.** After a limit, Codex [can automatically use credits you already have](https://help.openai.com/en/articles/12642688-chatgpt-rate-card-for-plus-pro-and-business), and automatic reload can buy more. Business seats use workspace credits.
- **API keys** are [billed separately](https://help.openai.com/en/articles/11369540-using-codex-with-your-chatgpt-plan).
- **Hooks, plugins and MCP servers** are on by default. Project MCP servers [can run outside the sandbox](https://developers.openai.com/codex/noninteractive), so a read-only sandbox alone does not isolate a run. `codex exec` offers `--ephemeral`, `--ignore-user-config`, `--ignore-rules` and `--skip-git-repo-check`. Their combined effect was not tested.

## Gaps

| ID | Gap | Needed |
| --- | --- | --- |
| X1 | What the limits look like when no period is running | Read-only trial with an authorized Plus account |
| X2 | Whether another app may start a period on a schedule | An answer from OpenAI |
| X3 | Whether automatic reload is on | A supported way to read the setting |
| X4 | Whether `accountId` and `workspaceRouting.chatgptAccountId` are the same kind of ID | The same read-only trial |
