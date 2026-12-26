# OpenCode Go

Tested with 1.19.6 on Ubuntu 24.04 x64, signed out. Sources read on 2026-12-26.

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
| `opencode --version`, `opencode auth list` | Read local state. Signed out, the list still exits with 0. |
| `opencode stats` | Local token and cost totals. Not a subscription allowance. |
| `opencode run` | Sends a request. Never run by the app. |
| `opencode auth login` and `logout` | Change the sign-in. Never run by the app. |

## Sign-in

`opencode auth list` prints styled text and has no structured output.

**A listed "OpenCode Go" does not prove a subscription.** One made-up `OPENCODE_API_KEY` lists both "OpenCode Go" and "OpenCode".

## Limits

The [Go page](https://opencode.ai/docs/console/go/) documents `GET https://opencode.ai/inference/go/v1/usage`. It needs the user's Go key. This app does not read, copy or ask for keys, so it does not call it. The fixtures keep its shape in case the CLI offers the same data later.

| Field | Meaning |
| --- | --- |
| `rolling`, `weekly`, `monthly` | The three limits. The weekly one resets on Monday at 00:00 UTC, the monthly one with the billing cycle. |
| `percent` | Whole number from 0 to 100. |
| `resetsAt` | ISO 8601. **Before a period starts, `rolling` always shows five hours from now**, so a moving reset time means nothing has started. |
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
