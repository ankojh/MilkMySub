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

`claude auth status --json` has no published schema. These values were observed signed out or with made-up keys:

| `authMethod` | `apiProvider` | Meaning |
| --- | --- | --- |
| `none` | `firstParty` | Signed out |
| `api_key` | `firstParty` | Metered. `apiKeySource` names the variable. |
| `oauth_token` | `firstParty` | A token from the environment. No plan is reported. |
| `third_party` | `bedrock` | Metered by a cloud provider |

`loggedIn` is true for a made-up key, so it does not prove a working sign-in. The output also contains local folder paths. Drop them.

## Limits

The [status line](https://code.claude.com/docs/en/statusline) receives `rate_limits.five_hour` and `rate_limits.seven_day`.

- `used_percentage` runs from 0 to 100 and can have decimals. `resets_at` is in Unix seconds.
- They appear only for Pro, Max and Ultra, or behind a gateway, and only after the first response in a session.
- Either window can be missing, and one is dropped once its reset time passes. **A missing window does not prove that no period is running.**
- Pro and Max have five-hour and weekly limits, and verified Ultra accounts weekly only. Max and Ultra also have a [weekly Fable limit](https://support.claude.com/en/articles/12429409-manage-usage-credits-for-paid-claude-plans) that the status line does not list.

## What can cost money or run other code

- **Usage credits.** Once turned on, requests past a limit [continue at API rates](https://support.claude.com/en/articles/12429409-manage-usage-credits-for-paid-claude-plans), and auto-reload can buy more. No CLI command was found that reports this setting.
- **Other credentials.** API keys, gateway tokens and key helpers [come before the subscription sign-in](https://code.claude.com/docs/en/authentication).
- **Hooks, plugins and MCP servers** run in normal sessions. `--safe-mode` and `--strict-mcp-config` limit them. `--bare` also skips the subscription sign-in.
- **Errors.** With `-p`, [check `is_error`](https://code.claude.com/docs/en/headless). `subtype` can still say `success`.

## Gaps

| ID | Gap | Needed |
| --- | --- | --- |
| C1 | Fields for a signed-in subscription, including the plan name | Read-only trial with an authorized account |
| C2 | No read-only command for limits | A new CLI operation. Until then, the optional status line |
| C3 | Whether usage credits are on | A supported way to read the setting |
