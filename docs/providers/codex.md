# Codex

Tested with 0.180.0 on Ubuntu 24.04 x64, signed out. Sources read on 2026-12-26.

## Automatic starts

**The original audit did not establish permission for unattended use.** These have a five-hour limit, and ["your first request that uses the five-hour allowance after a period ends starts the next one"](https://help.openai.com/en/articles/20001516-managing-usage-with-gpt-6-astra-in-chatgpt-and-codex). Two things are missing:

1. **Permission (X2).** `codex exec` [reuses the saved sign-in](https://developers.openai.com/codex/noninteractive), and running it with a ChatGPT account is a [documented advanced path](https://developers.openai.com/codex/auth/ci-cd-auth) for "trusted private automation". But OpenAI recommends API keys for automation, and its [terms](https://openai.com/policies/row-terms-of-use/) forbid circumventing "any rate limits or restrictions". No page was found that covers another app starting a period on a schedule.
2. **Proof that no period is running (X1).** The app server has no field for it. Zero percent used or a past reset time is not proof.

**No-go for Pro 100/200/500 and Business Premium.** They have a weekly allowance with no five-hour limit, so an early message gains nothing.

**Unknown for the other plans.** Free, Go, Enterprise and Edu period rules were not established. Older Business Codex seats [use credits from the first request](https://help.openai.com/en/articles/12642688-chatgpt-rate-card-for-plus-pro-and-business).

**To unblock Plus and Business Standard:** an answer from OpenAI on X2, then a read-only trial for X1 and a way to rule out X3. X5 to X8 need a decision too.

## Commands

| Command | Effect |
| --- | --- |
| `codex --version`, `codex login status` | Read local state. Signed out, the second exits with 1. |
| App server `account/read` with `refreshToken: false` | Reads the account. |
| App server `account/rateLimits/read` | Asks OpenAI for the limits. Needs a ChatGPT sign-in. |
| App server `config/read`, `configRequirements/read` | Read the configuration. Only before a start. |
| `codex exec` | Uses the allowance. [Scheduled command](#how-a-start-would-work). |
| App server `turn/start` | Uses the allowance. Never run by the app. |
| App server `account/rateLimitResetCredit/consume` | Spends a reset credit. Never run by the app. |
| App server `account/sendAddCreditsNudgeEmail` | Sends an email. Never run by the app. |

The [app server](https://developers.openai.com/codex/app-server) is meant for "deep integration inside your own product". The CLI help still marks it experimental, so check it again with each version. Starting it contacts `chatgpt.com` and `api.github.com`, even signed out.

## How the app reads it

Unless disconnected, this provider is checked when you open setup or Settings and again as soon as the window regains focus. You can also check manually. Connected providers [refresh](../architecture.md#refreshing) on launch and wake.

The [adapter](../../crates/providers/src/codex.rs) starts an app server for each check or [refresh](../architecture.md#refreshing) and ends it afterwards, also when the app closes.

- It asks for limits only with a ChatGPT sign-in, and refuses anything the server asks of it, such as tokens or approvals.
- After an exit, an incomplete message or an overload error it tries twice more, 0.25 and 1 second later. A whole check may take 30 seconds.
- If the account changes during a check, it drops the answers and reads again. After a limits update it reads the limits again, because the update carries only some fields.
- Each value is checked alone. A percentage over 100 or a reset time beyond the period is reported as unverified, and the others stay visible.
- `accountId` and `userId` together identify an allowance. If one is missing, or `accountId` keeps differing from `workspaceRouting.chatgptAccountId`, the limits stay visible and the allowance unidentified (X4).
- When the limits fail, Codex may not name the account. If the label or plan then differs from the last result, the app drops the old limits. If both are equal, it can't see a switch to another account, and keeps the old limits marked as stale. They never allow an automatic start.
- The app keeps only IDs derived from these identifiers, and a masked email address if there is no workspace name.
- A period counts as starting with the first request only for the five-hour limit on Plus with the tested version. Every other rule is unknown.

## How a start would work

The [local scheduler](../architecture.md#send-decision) can launch this command for an enabled Plus schedule on 0.180.0. The provider audit above records the outstanding limitations.

1. **Refuse early.** Without permission nothing runs, not even a check. It also refuses with any version other than the tested one, and with an API key, access token or other OpenAI address in the app's environment. The CLI would not get those variables anyway.
2. **Check the route** in one app server. The provider must be OpenAI with its usual addresses, without a profile or forced sign-in method, and the sign-in stored in Codex's file. An administrator's configuration or requirements refuse, and so does text in `AGENTS.md` or `AGENTS.override.md` in the Codex folder. Then the account must be the expected one, signed in with ChatGPT and without credits. Whatever is missing or unknown refuses.
3. **Send once** with `codex exec`, unless the approval has run out by now. The message goes over stdin and the folder is empty. The model's text is dropped.
4. **Judge the end.** Only exit code 0 with a `turn.completed` event counts as accepted. Once the CLI ran, everything else is uncertain, counts as sent and is not tried again.
5. **Read the limits once more.** The start is confirmed only if no five-hour reset lay ahead before and one does now.

A person can try the same command [by hand](codex-live-start.md).

### Isolation

Checked on 2026-12-26 with 0.180.0 on Linux, against a model server on the same computer and with every other connection blocked. The temporary home held hooks, a `notify` program, an MCP server, skills, developer instructions and `AGENTS.md` files that leave a mark.

| | Plain `codex exec` | With the options the app uses |
| --- | --- | --- |
| Hooks, `notify`, MCP server | Ran | Did not run, also with hook trust bypassed |
| A command requested by the model | Ran | Refused by the CLI, no file written |
| Developer instructions, skills, `AGENTS.md` in or above the folder | Sent to the model | Not sent |
| `AGENTS.md` in the Codex folder | Sent | **Still sent.** So the app refuses when there is one (X6) |
| Conversation saved | Yes | No. Codex still writes its logs and state files in its own folder, without the message |

A wrong option name ends the CLI before it sends anything.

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
- **Hooks, plugins and MCP servers** are on by default. Project MCP servers [can run outside the sandbox](https://developers.openai.com/codex/noninteractive), so a read-only sandbox alone does not isolate a run. `--ephemeral`, `--ignore-user-config`, `--ignore-rules` and `--skip-git-repo-check` are not enough either. [What is needed](#isolation).

## Gaps

| ID | Gap | Needed |
| --- | --- | --- |
| X1 | What the limits look like when no period is running | Read-only trial with an authorized Plus account |
| X2 | Whether another app may start a period on a schedule | An answer from OpenAI |
| X3 | Whether automatic reload is on | A supported way to read the setting |
| X4 | Whether `accountId` and `workspaceRouting.chatgptAccountId` are the same kind of ID | The same read-only trial |
| X5 | Codex repeats a failed request by itself: 6 requests after a broken answer and 30 after server errors in our test. For its own provider this can't be turned off, so "one start" can be several requests | A supported option, or a decision that the app's time limit is enough |
| X6 | No option leaves out `AGENTS.md` in the Codex folder. The app refuses when it has text | A supported option |
| X7 | Hooks and settings from an administrator were not tested. The app refuses when it sees any | A test on a managed computer |
| X8 | A failure is explained only in text for people, so a refusal by OpenAI looks like any other failure and counts as sent | Error codes in the output |
| X9 | No supported option limits what one [queued task](README.md#queued-tasks) can use. The token budget is under development and off by default | A supported token limit for `codex exec` |
