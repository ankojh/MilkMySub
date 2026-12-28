# Claude Code

Tested with 2.1.358 on Ubuntu 24.04 x64, signed out. `/usage` was tried with 2.1.358 on a signed-in Pro account on 2026-12-27. Sources read on 2026-12-26.

## Automatic starts

**The original provider audit did not establish permission for unattended requests.** Review these limitations before enabling local scheduling.

- "Anthropic does not permit third-party developers to offer Claude.ai login into their own applications, or to route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users." ([Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance))
- The [Consumer Terms](https://www.anthropic.com/legal/consumer-terms) bar access "through automated or non-human means" unless it uses an API key or Anthropic explicitly permits it.
- The [login article](https://support.claude.com/en/articles/13189465-log-in-to-your-claude-account) prohibits routing "third-party traffic against subscription limits" and tells developers to use API keys.

Evidence the other way does not settle it. `claude setup-token` is [documented for CI and scripts](https://code.claude.com/docs/en/authentication), and `claude -p` and third-party app usage [still draw from subscription limits](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan). These describe a user's own scripts and how usage is counted. They do not give an app permission to send on a schedule.

The [local scheduler](../architecture.md#send-decision) runs the installed CLI for the account owner after explicit schedule confirmation. It does not establish that Anthropic authorizes this use. The limitations below still apply.

## Commands

| Command | Effect |
| --- | --- |
| `claude --version` | Reads local state. |
| `claude auth status --json` | Reads local state. Signed out it exits with 1. |
| `claude -p "/usage" --output-format json --safe-mode --strict-mcp-config --no-session-persistence` | Runs the built-in `/usage` command inside the CLI (2.1.358 or later). Sends no prompt (`num_turns: 0`, `duration_api_ms: 0`, `total_cost_usd: 0`). |
| `claude -p` (any other prompt), any interactive message | Uses the allowance. Never run by the app. |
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

Without a plan name the app shows the plan as not reported, and everything else works the same. No documented value marks a gateway, so an `apiProvider` that the app doesn't know counts as another kind of sign-in, without subscription limits. The answer can hold personal data. The app also checks the email, organization ID, stored login organization UUID and API key source. It uses a masked address for display and derives local IDs from the organization and address. A change to either requires a new schedule.

`loggedIn` is true for a made-up key, so it does not prove a working sign-in. The output also contains local folder paths. Drop them.

## Limits

From version 2.1.358, `claude -p "/usage" --output-format json --safe-mode --strict-mcp-config --no-session-persistence` reports current subscription usage without sending a model prompt (`num_turns: 0`, `duration_api_ms: 0`, `total_cost_usd: 0`). Run with `TZ=UTC`, its `result` text includes lines for `Current session` and `Current week (all models)` with used percentages and UTC reset times, and the JSON envelope includes `credential_expires_at`. These readings do not establish inactivity. A local schedule uses the zero-use estimate described below.

As an optional fallback in the desktop app, the [status line](https://code.claude.com/docs/en/statusline) receives `rate_limits.five_hour` and `rate_limits.seven_day`.

- `used_percentage` runs from 0 to 100 and can have decimals. `resets_at` is in Unix seconds.
- They appear only for Pro, Max and Ultra, or behind a gateway, and only after the first response in a session.
- Either window can be missing, and one is dropped once its reset time passes. **A missing window does not prove that no period is running.**
- Pro and Max have five-hour and weekly limits, and verified Ultra accounts weekly only. Max and Ultra also have a [weekly Fable limit](https://support.claude.com/en/articles/12429409-manage-usage-credits-for-paid-claude-plans) that neither `/usage` nor the status line lists.

## How the app reads it

Unless disconnected, this provider is checked when you open setup or Settings and again as soon as the window regains focus. You can also check manually. Connected providers [refresh](../architecture.md#refreshing) on launch, on wake, and every five minutes while the window is visible (when the CLI is 2.1.358 or later).

MilkMySub runs `claude auth status --json`. An answer whose exit code and `loggedIn` disagree, or that lacks `loggedIn` or `authMethod`, is refused. API keys, cloud providers and unknown providers show no subscription limits. The app can't tell whether usage credits are on (gap C3), so it never calls the billing subscription-only.

When `auth status` shows a first-party subscription sign-in and the discovered CLI version is 2.1.358 or later, MilkMySub runs `claude -p "/usage" --output-format json --safe-mode --strict-mcp-config --no-session-persistence` through the process runner with `TZ=UTC`, an empty working folder, time and output caps, and without inherited API keys or cloud credentials. Older or unknown versions are never started with `-p`, leave limits missing, and suggest updating Claude Code.

Stdout is parsed strictly and stderr warnings are ignored:

- The JSON envelope must have `type: "result"`, `subtype: "success"`, `is_error: false`, and `num_turns: 0`.
- Only `Current session:` and `Current week (all models):` lines before `What's contributing` are read, in either order.
- An explicit `0% used` or `No usage yet` without a reset yields a zero reading with no known reset.
- A reset time has no year and may omit minutes on the hour (`5am`, `7:30am`). It must end in `(UTC)`, and the app chooses the year that makes it the next such instant after the reading.
- Any line in another format leaves that limit not reported. All other text is discarded without storing or logging it.

To bind limits to the right account, MilkMySub checks `auth status --json` again after `/usage` and keeps the limits only when the sign-in stayed the same and `credential_expires_at` matches `loginExpiresAt`.

A direct `/usage` reading wins over status-line samples. If `/usage` gives no limits, the desktop app falls back to samples kept by the optional status line helper. The `mms` command-line tool reads `/usage` directly and has no status line command.

### The status line helper

In the desktop app, `milkmysub-status-line` is an optional fallback that reads the status line input and keeps `used_percentage` and `resets_at` of the two windows, with the time they arrived. Nothing else is stored, logged or shown. It prints nothing, always succeeds, and gives up after half a second.

Setup and removal each show the command before and after, and change nothing until the user confirms. If the settings changed after the preview, nothing is written. Only the `statusLine` value in the user's `settings.json` is replaced. An existing command is wrapped: it gets the same input, and its output and exit code are the ones Claude Code sees, even when the helper is missing or fails. Removal puts back the user's part as it is then, including later edits.

The app shows the setting to copy instead of writing it when:

- an administrator manages the status line or hooks,
- the settings file is a link, is read-only or isn't valid JSON,
- the status line isn't a command,
- on Windows, the command would differ between Git Bash and PowerShell. That is every existing command, and paths with spaces or special characters.

To remove it without the app, delete `statusLine` from `settings.json`, or keep only the lines between `{` and `}` at the end of its command.

### Which sign-in a limit belongs to

For a direct subscription reading the local schedule key combines the organization UUID and email from `auth status`. The stored login organization must match. This key can survive expiry renewal. The optional status line fallback stays unresolved and uses an expiry hash only to discard samples after a login change. It cannot authorize a send.

- For direct `/usage` readings, `auth status` before and after must show the same sign-in and `credential_expires_at` must match `loginExpiresAt`.
- At a check, a different sign-in, a sign-out or another kind of sign-in deletes the kept status-line limits.
- The helper adds limits only for a Claude Code process that started after the app saw the current sign-in. Sessions already open may still use the previous account.
- It adds none when the session has an API key, token, gateway or cloud provider in its environment, or uses another configuration folder.
- Without `loginExpiresAt`, the app keeps no status-line limits and suggests updating Claude Code and signing in again.

A limit past its reset time is shown as expired, and one older than ten minutes (an hour for passive status-line fallback readings) as possibly changed. When a limit is missing, its last value stays with its time. A missing limit is never shown as a new period.

### Limitations

- Direct `/usage` parsing depends on Claude Code's formatted text and requires version 2.1.358 or later. If the text format changes, affected limits are reported as not reported instead of guessed.
- A sign-in change shows only at the next check. If the user signs in to another account and starts a session before checking, that session's status-line limits are kept until the check, which then deletes them. They are never shown.
- If `loginExpiresAt` moves during one sign-in, it looks like a new sign-in. Kept status-line limits are then deleted and shown as waiting for new ones. They are never attributed to another account.
- If the provider lowers the usage within a period, an older higher status-line value stays until the reset.
- Status lines from project settings, `--settings`, and settings managed through macOS profiles, the Windows registry or a server are not seen. They can replace the user's status line, and then no fallback limits arrive.
- With [`CLAUDE_CODE_SUBPROCESS_ENV_SCRUB`](https://code.claude.com/docs/en/env-vars#what-the-subprocess-environment-scrub-removes) set, Claude Code removes credentials from the environment of the programs it starts. The helper can't see those.
- A settings file that didn't exist remains as `{}` after removal.
- An AppImage has a different folder at each launch. There the app keeps a copy of the helper in `helper` inside its data directory and updates it at launch. Remove the status line setup before you delete that directory.
- Moving the app breaks the helper's path. The user's own status line still works, and Settings offers an update.

## What can cost money or run other code

- **Usage credits.** Once turned on, requests past a limit [continue at API rates](https://support.claude.com/en/articles/12429409-manage-usage-credits-for-paid-claude-plans), and auto-reload can buy more. No CLI command was found that reports this setting.
- **Other credentials.** API keys, gateway tokens and key helpers [come before the subscription sign-in](https://code.claude.com/docs/en/authentication).
- **Hooks, plugins and MCP servers** run in normal sessions. `--safe-mode` and `--strict-mcp-config` limit them. `--bare` also skips the subscription sign-in.
- **Errors.** With `-p`, [check `is_error`](https://code.claude.com/docs/en/headless). `subtype` can still say `success`.

## Scheduled print command

A local scheduled start needs a confirmed revision, fresh readings and a matching account. The shared runner checks permission again before launch.

- **Estimated inactivity (C2).** A direct subscription reading with zero short usage and no future reset may qualify. A missing row or a status line sample cannot qualify. The CLI does not explicitly confirm inactivity.
- **Possible extra charges (C3).** The CLI cannot rule out usage credits. Check the provider's billing controls before sending anything yourself.
- **Incompatible CLI or settings.** Only 2.1.358 was tested. Check the version and sign-in. Keep managed or unrecognized configurations in monitoring mode.

The [manual procedure](claude-live-start.md) lists the exact print arguments and [environment controls](https://code.claude.com/docs/en/env-vars). The runner passes the approved message on stdin in a new empty directory and caps time and output. It never resumes a session. The isolated account check puts `--safe-mode --setting-sources ""` before `auth status --json`. It must show first-party Claude login and an unexpired login matching the scheduled user and organization. Safe mode preserves authentication according to CLI help. We have not confirmed subscription billing in print mode.

A start refuses inherited `ANTHROPIC_*` and `CLAUDE_*` variables except the configuration directory. It refuses the local administrator directory, local settings overrides, unreadable or linked settings, and any top-level user setting outside the list below. This excludes `env`, `apiKeyHelper`, login controls, gateway settings and billing overrides such as fast mode. Non-file policy remains unverified (C5).

Only a zero exit and a single successful JSON result with one turn, `end_turn`, no API error and `is_error: false` count as accepted. Token counts and cost estimates do not establish subscription use or a reset. The app discards response text. Anything else after launch counts as possibly sent, including a rate limit or interruption. Never resend. Print mode produced no status line observation. Only a later valid reading could confirm the reset.

### Local isolation check

Ubuntu 24.04 x64, Claude Code 2.1.358, disposable home and configuration, dummy key, local HTTP server on 127.0.0.1. Landlock restricted TCP connects to the mock port and a socket filter blocked datagram and non-IPv4 sockets. No account or live service was used. Outside CI, we compared ordinary JSON print mode with a one-turn limit against the full command.

| Probe | Ordinary print | Isolated print |
| --- | --- | --- |
| SessionStart command and user MCP server | Both ran | Neither ran |
| Instructions in config, parent and working folders, plus a user skill | All four markers sent | None sent |
| Tools in request | 12 | 0 |
| New session transcript | Yes | No |
| Status line command | Did not run | Did not run |

The [documented settings](https://code.claude.com/docs/en/settings-reference) allowed in `settings.json` are:

- `$schema`, `statusLine`, `hooks`, `enabledPlugins`
- `model`, `permissions`, `language`, `outputStyle`, `attribution`
- `theme`, `editorMode`, `spinnerTipsEnabled`, `showTurnDuration`, `verbose`, `respectGitignore`, `promptSuggestionEnabled`

With the hook and status line installed, we varied plugin enablement and the last two groups one key at a time and together. Ordinary print picked Haiku when `model` was set to `haiku`. The isolated command with `--setting-sources ""` kept the baseline model even with that setting. Permission rules granting Bash and Read, asking for Edit, denying Write, adding a directory and selecting `acceptEdits` exposed no tools or instructions. In all isolated cases the mock saw one request identical to the baseline apart from session metadata. No marker command ran.

The existing transcript and `settings.json` stayed byte-for-byte unchanged in the isolated run. Claude still wrote internal state to `.claude.json`, including migration and built-in plugin metadata on first use. A second isolated invocation left the initialized JSON unchanged, including the MCP configuration. Safe mode disables installed custom plugins according to help. Built-in and managed plugins are outside that guarantee.

With the isolated arguments but default retries, HTTP 500 caused eight requests before the 100-second cutoff. With the listed controls, success, HTTP 500, HTTP 429, an empty stream and a tool call each produced exactly one request. The requested shell command did not run. The tool case reported the turn limit, and the error responses could still say `success` with `is_error: true`. No supported response proved that all attempts were rejected.

## Gaps

| ID | Gap | Needed |
| --- | --- | --- |
| C1 | Stability of the signed-in fields, including `loginExpiresAt` and the undocumented plan name | Read-only trial with an authorized account |
| C2 | Closed for display from 2.1.358 via `claude -p "/usage"` (`num_turns: 0`). Still no start-grade usage source that proves an inactive period or binds a scheduled start to an account | A structured CLI operation that reports period state and account identity for starts |
| C3 | Whether usage credits are on | A supported way to read the setting |
| C4 | Whether `loginExpiresAt` keeps exactly the same value during one sign-in. It is documented only as the latest expected end. If it moves, kept status-line limits are dropped and shown as waiting, never attributed to another account | Repeated read-only checks with an authorized account |
| C5 | Managed hooks can survive safe mode. Server policy, Windows registry and macOS profiles cannot be ruled out by inspecting the settings directory | A supported check for effective policy before launch |
| C6 | Account or policy can change between status and print. Retry behavior and authentication were not verified on a subscription | A way to bind the request to the checked account and policy, and an authorized trial |
| C7 | No option limits what one [queued task](README.md#queued-tasks) can use. The budget is an estimate that one answer can pass | A limit that the CLI or the provider applies before the use |
