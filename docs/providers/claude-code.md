# Claude Code

Tested with 2.1.358 on Ubuntu 24.04 x64, signed out. Sources read on 2026-12-26.

## Automatic starts

**No-go for every plan.**

- "Anthropic does not permit third-party developers to offer Claude.ai login into their own applications, or to route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users." ([Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance))
- The [Consumer Terms](https://www.anthropic.com/legal/consumer-terms) bar access "through automated or non-human means" unless it uses an API key or Anthropic explicitly permits it.
- The [login article](https://support.claude.com/en/articles/13189465-log-in-to-your-claude-account) prohibits routing "third-party traffic against subscription limits" and tells developers to use API keys.

Evidence the other way does not settle it. `claude setup-token` is [documented for CI and scripts](https://code.claude.com/docs/en/authentication), and `claude -p` and third-party app usage [still draw from subscription limits](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan). These describe a user's own scripts and how usage is counted. They do not give an app permission to send on a schedule.

**To unblock:** written confirmation from Anthropic that a local app may run the user's own signed-in `claude` on a schedule. C2 and C3 would still need an answer.

## Commands

| Command | Effect |
| --- | --- |
| `claude --version` | Reads local state. |
| `claude auth status --json` | Reads local state. Signed out it exits with 1. |
| `claude -p`, any interactive message | Uses the allowance. Never run by the app. |
| `claude setup-token`, `claude auth login` | Changes the sign-in. Never run by the app. |

## Sign-in

`claude auth status --json` is partly documented. The [CLI reference](https://code.claude.com/docs/en/cli-reference) lists the exit codes, `configDirectory`, `loginExpiresAt` and the values of `authMethod`: `none`, `claude.ai`, `oauth_token`, `api_key`, `api_key_helper` and `third_party`. These answers were observed signed out or with made-up keys:

| `authMethod` | `apiProvider` | Meaning |
| --- | --- | --- |
| `none` | `firstParty` | Signed out |
| `api_key` | `firstParty` | Metered. `apiKeySource` names the variable. |
| `oauth_token` | `firstParty` | A token from the environment. No plan is reported. |
| `third_party` | `bedrock` | Metered by a cloud provider |

These were not observed:

| Value | Meaning | Source |
| --- | --- | --- |
| `authMethod` `claude.ai` | Signed in with a Claude account | CLI reference, value only |
| `authMethod` `api_key_helper` | Metered. [A script supplies the key](https://code.claude.com/docs/en/authentication). | CLI reference, value only |
| `loginExpiresAt` | The [latest expected end](https://code.claude.com/docs/en/authentication#check-when-a-stored-login-ends) of a stored login, from 2.1.318. Can be null. | CLI reference |
| `subscriptionType` | Plan name | **Unverified.** Not documented. A [user's report](https://github.com/anthropics/claude-code/issues/111113) shows it, as null on a Pro plan. |

Without a plan name the app shows the plan as not reported, and everything else works the same. No documented value marks a gateway, so an `apiProvider` that the app doesn't know counts as another kind of sign-in, without subscription limits. The answer can hold personal data. The app reads only `loggedIn`, `authMethod`, `apiProvider`, `loginExpiresAt` and `subscriptionType`.

`loggedIn` is true for a made-up key, so it does not prove a working sign-in. The output also contains local folder paths. Drop them.

## Limits

The [status line](https://code.claude.com/docs/en/statusline) receives `rate_limits.five_hour` and `rate_limits.seven_day`.

- `used_percentage` runs from 0 to 100 and can have decimals. `resets_at` is in Unix seconds.
- They appear only for Pro, Max and Ultra, or behind a gateway, and only after the first response in a session.
- Either window can be missing, and one is dropped once its reset time passes. **A missing window does not prove that no period is running.**
- Pro and Max have five-hour and weekly limits, and verified Ultra accounts weekly only. Max and Ultra also have a [weekly Fable limit](https://support.claude.com/en/articles/12429409-manage-usage-credits-for-paid-claude-plans) that the status line does not list.

## How the app reads it

Unless disconnected, this provider is checked when you open setup or Settings and again as soon as the window regains focus. You can also check manually. Connected providers [refresh](../../README.md#refreshing) on launch and wake.

MilkMySub runs `claude auth status --json` and reads the limits that the helper kept. It sends no message. An answer whose exit code and `loggedIn` disagree, or that lacks `loggedIn` or `authMethod`, is refused. API keys, cloud providers and unknown providers show no subscription limits. The app can't tell whether usage credits are on (gap C3), so it never calls the billing subscription-only.

### The status line helper

`milkmysub-status-line` reads the status line input and keeps `used_percentage` and `resets_at` of the two windows, with the time they arrived. Nothing else is stored, logged or shown. It prints nothing, always succeeds, and gives up after half a second.

Setup and removal each show the command before and after, and change nothing until the user confirms. If the settings changed after the preview, nothing is written. Only the `statusLine` value in the user's `settings.json` is replaced. An existing command is wrapped: it gets the same input, and its output and exit code are the ones Claude Code sees, even when the helper is missing or fails. Removal puts back the user's part as it is then, including later edits.

The app shows the setting to copy instead of writing it when:

- an administrator manages the status line or hooks,
- the settings file is a link, is read-only or isn't valid JSON,
- the status line isn't a command,
- on Windows, the command would differ between Git Bash and PowerShell. That is every existing command, and paths with spaces or special characters.

To remove it without the app, delete `statusLine` from `settings.json`, or keep only the lines between `{` and `}` at the end of its command.

### Which sign-in a limit belongs to

Claude Code gives no account ID with the limits, so they are always marked unresolved. The app never uses the email address, organization or plan to match them. It recognizes a sign-in by a hash of `loginExpiresAt`. Anthropic says that [using Claude Code doesn't extend the login](https://code.claude.com/docs/en/authentication#check-when-a-stored-login-ends), so the value should change only with a new sign-in. That it stays exactly the same was not observed (gap C4).

- At a check, a different sign-in, a sign-out or another kind of sign-in deletes the kept limits.
- The helper adds limits only for a Claude Code process that started after the app saw the current sign-in. Sessions already open may still use the previous account.
- It adds none when the session has an API key, token, gateway or cloud provider in its environment, or uses another configuration folder.
- Without `loginExpiresAt`, the app keeps no limits and suggests updating Claude Code and signing in again.

A limit past its reset time is shown as expired, and one older than an hour as possibly changed. When a limit is missing, its last value stays with its time. A missing limit is never shown as a new period.

### Limitations

- A sign-in change shows only at the next check. If the user signs in to another account and starts a session before checking, that session's limits are kept until the check, which then deletes them. They are never shown.
- If `loginExpiresAt` moves during one sign-in, it looks like a new sign-in. The kept limits are then deleted and shown as waiting for new ones. They are never attributed to another account.
- If the provider lowers the usage within a period, the old, higher value stays until the reset.
- Status lines from project settings, `--settings`, and settings managed through macOS profiles, the Windows registry or a server are not seen. They can replace the user's status line, and then no limits arrive.
- With [`CLAUDE_CODE_SUBPROCESS_ENV_SCRUB`](https://code.claude.com/docs/en/env-vars#what-the-subprocess-environment-scrub-removes) set, Claude Code removes credentials from the environment of the programs it starts. The helper can't see those.
- A settings file that didn't exist remains as `{}` after removal.
- Moving the app breaks the helper's path. The user's own status line still works, and Settings offers an update.

## What can cost money or run other code

- **Usage credits.** Once turned on, requests past a limit [continue at API rates](https://support.claude.com/en/articles/12429409-manage-usage-credits-for-paid-claude-plans), and auto-reload can buy more. No CLI command was found that reports this setting.
- **Other credentials.** API keys, gateway tokens and key helpers [come before the subscription sign-in](https://code.claude.com/docs/en/authentication).
- **Hooks, plugins and MCP servers** run in normal sessions. `--safe-mode` and `--strict-mcp-config` limit them. `--bare` also skips the subscription sign-in.
- **Errors.** With `-p`, [check `is_error`](https://code.claude.com/docs/en/headless). `subtype` can still say `success`.

## Gaps

| ID | Gap | Needed |
| --- | --- | --- |
| C1 | Fields for a signed-in subscription, including `loginExpiresAt` and the undocumented plan name. Never seen in an answer | Read-only trial with an authorized account |
| C2 | No read-only command for limits | A new CLI operation. Until then, the optional status line. Not tried in a signed-in session |
| C3 | Whether usage credits are on | A supported way to read the setting |
| C4 | Whether `loginExpiresAt` keeps exactly the same value during one sign-in. It is documented only as the latest expected end. If it moves, kept limits are dropped and shown as waiting, never attributed to another account | Repeated read-only checks with an authorized account |
