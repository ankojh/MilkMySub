# Claude Code live start check

**Anthropic's [terms and guidance](claude-code.md#automatic-starts) do not allow this app to send on a subscription today.** This unrun procedure needs written provider clearance and the account owner's explicit approval before anyone runs it. Never run it in CI. Leave the app locked.

One real request consumes allowance, may open a five-hour window and counts toward the weekly limit. A CLI can repeat a failed request. The retry controls below have only been checked against a local server.

## Before

1. Use a personal Pro account on an unmanaged Linux machine with Claude Code 2.1.358. Check with `claude --version`. Close other sessions. Stop if anyone else can use the account during the check.
2. In Claude Settings → Usage, turn off usage credits and automatic reload. Stop if you can't rule out paid fallback. Record the time locally and check the weekly allowance. The previous five-hour reset must have passed with no subsequent use. A missing meter alone proves nothing.
3. Use a clean terminal with no API keys, tokens, gateway, cloud routing, key helpers, custom configuration directory or managed settings. Check that `env | cut -d= -f1 | grep -E '^(ANTHROPIC_|CLAUDE_)'` prints nothing. Use the default configuration with only the optional status line set. Leave existing settings alone if they differ and stop.
4. In MilkMySub, check the sign-in and note the last status line observation and time. In a new empty directory (`cd "$(mktemp -d)"`), run `claude --safe-mode --setting-sources "" auth status --json`. Check locally for the intended sign-in, `loggedIn: true`, `claude.ai`, `firstParty`, a future login expiry and no API key source. Stop on any ambiguity. Never save or share this output.

## Send once

Run in that directory. Stop with Ctrl+C after two minutes. Whatever happens, **never repeat the request to verify it**.

```sh
printf %s 'Reply with OK.' | env CLAUDE_CODE_MAX_RETRIES=0 \
  CLAUDE_CODE_DISABLE_NONSTREAMING_FALLBACK=1 CLAUDE_CODE_DISABLE_MODEL_ACCESS_FALLBACK=1 \
  CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK=1 CLAUDE_CODE_DISABLE_REPLAYED_THINKING_PROBE=1 \
  CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 claude -p --max-turns 1 --output-format json \
  --tools "" --no-session-persistence --safe-mode --strict-mcp-config \
  --disable-slash-commands --permission-mode dontAsk --setting-sources ""
```

## After

1. Check the exit code immediately with `echo $?`. Only zero with a JSON result reporting success, one turn, `is_error: false`, no API error and `stop_reason: end_turn` indicates acceptance. Treat any other outcome as possibly sent.
2. Check Claude Settings → Usage for a new reset near five hours after the request and for any credit charge. Compare with the earlier state. Confirm that the subscription paid and that settings and old sessions are intact. Report unexpected changes and stop.
3. Print mode supplies no status line sample. MilkMySub must leave an accepted request unconfirmed. At the next ordinary interactive use, check whether a fresh sample shows that same reset. A later sample without clear account and timing evidence cannot attribute a reset to this request.
4. Restore any billing preferences you changed. Record only OS, version, exit code, field presence, whether the reset appeared and the delay. Keep account details, CLI output, message text and usage values out of the repository.
