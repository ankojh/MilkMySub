# OpenCode Go

Tested with 1.19.6 on Ubuntu 24.04 x64, without a saved login. Sources read on 2026-12-26.

## Automatic starts

**No-go for Go, Go Plus and Go Teams.** The CLI does not report whether Go is active (O1), how much is left (O2), or whether paid balance is used after a limit (O3). Without those the app could send a request that costs money or starts nothing.

Permission is also doubtful:

- The [terms](https://opencode.ai/legal/terms-of-service) bar "any processes that run or are activated while you are not logged into the Services". How that applies to a local scheduler is unclear.
- Go is [designed for coding agents](https://opencode.ai/docs/console/go/), and clients should "send typical coding agent traffic". A message sent only to start a period is not that.

In favor, `opencode run` is [designed for scripts and CI jobs](https://opencode.ai/docs/cli/).

**To unblock:** a CLI operation that reports membership, limits and the balance setting, then an answer from OpenCode on the terms.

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

Unless disconnected, this provider is checked when you open setup or Settings and again as soon as the window regains focus. You can also check manually. Connected providers [refresh](../../README.md#refreshing) on launch and wake.

The app lists providers with `opencode auth list`. It never opens the credential file.

- **Shown:** the names of saved providers, with Go, OpenCode Zen (listed as "OpenCode") and other providers kept apart. The file's location and the kind of login are dropped.
- **Checked:** each block of the list ends with a count. The login kind must follow each name in another text style, so that it is never taken for part of the name. If the count or the layout does not match, the app says that it cannot read the answer.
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
