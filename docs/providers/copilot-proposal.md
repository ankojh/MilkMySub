# Proposal: read GitHub Copilot usage

Written on 2026-12-27. **Not approved and not built.** The evidence is in the [report](copilot.md).

## Result for the user

**Overview** shows the plan, the monthly limit in percent and credits, the reset and the extra usage state. The app never sends a prompt. There is nothing to schedule.

## Step 1. Trial

Do this before any code. Use an account whose owner agrees. Record only which fields are present, never their values.

1. Start `copilot --headless --no-auto-update --stdio`, as the [SDK does](https://github.com/microsoft/copilot-sdk/blob/main/nodejs/src/client.ts).
2. Ask for `account.getCurrentAuth` and `account.getQuota`. Record which form the limits have: `quotaSnapshots`, or `meters` and `details`.
3. Compare the result with the usage page of GitHub. Check that the used credits do not change.

**Stop if** the answer has no percentage or reset, if the read uses credits, or if it needs a session.

## Step 2. Adapter

| Part | Plan |
| --- | --- |
| Discovery | Search for `copilot` in the npm, Homebrew, WinGet and `~/.local/bin` folders. Run `--version`. |
| Process | The SDK reads messages with a length header. The [session of the app](../../crates/providers/src/process.rs) reads one message per line, so it needs a second reader. |
| Requests | Only the two reads above, and a handshake if the trial shows one. A test compares every message. |
| Login | The app starts each CLI without the tokens in the user's environment. So it reads only the saved login. It never opens a credential file. |
| Limits | Use `quotaSnapshots`, the only form in SDK 2.0.16. GitHub documents it as the monthly allowance, so map it to the monthly period with a fixed reset. The unreleased `main` branch replaces it with `meters` and `details`. Support that form only after a trial shows it. |
| Extra usage | Show it only as reported. If the field is missing, show "Not reported". |
| Identity | A local ID from `host` and `login`, never shown. In an organization the pool stays unresolved, because its scope is unknown. |
| Versions | The interface is experimental. Check each answer strictly. For a version that was not tested, show the usual note. |
| Permission | Not cleared for starts and tasks. `execute` returns "unsupported". |

Then follow the [list for a new provider](adding-a-provider.md#add-a-real-provider).

## Tests

A fake CLI with made-up answers for: signed out, a personal plan, an organization, unlimited, extra usage, a missing reset, an unknown field and an error. The [shared contract](adding-a-provider.md) and the UI test apply too.

## Not included

Prompts, automatic starts, queued tasks, sign-in, tokens and calls to the web interface of GitHub.

## Open questions

1. Does the read use credits or start a session?
2. Does an organization report its pool or the part of the user?
3. Are weekly limits reported, and for which plans? `quotaSnapshots` has no field for the length of a period, so the app cannot recognize a weekly limit in it.
4. Does the CLI use the login of `gh` if it has no saved login? The app must then show whose account it is.
