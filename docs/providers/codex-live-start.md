# Codex: one real start, by hand

Nobody has run this. **It uses real allowance and needs the explicit yes of the account's owner first.** Never run it in CI, on a schedule, or with someone else's account.

It answers what no fake can: whether one request sent this way starts a five-hour period, and whether the reset shows up afterwards. It also shows what the limits look like before a period runs ([X1](codex.md#gaps)). The app stays locked: you run the command yourself.

## What it costs

- One request. Codex adds about 33 KB of its own instructions to the message, so it uses more than the message alone.
- It starts a five-hour period and counts towards the weekly limit.
- With a connection problem Codex sends the request again by itself, up to 30 times in our test ([X5](codex.md#gaps)).
- With credits, automatic reload or an API key it can cost money. That is why they go off first.

## Before

1. Use a Plus account and Codex CLI 0.180.0. Check with `codex --version` and `codex login status`, which must say that you use ChatGPT.
2. In ChatGPT under Settings > Usage, turn off automatic reload. Go on only if the account has no credits, because Codex can use existing ones after a limit. If you can't tell, stop.
3. On a workspace account, stop: an administrator controls the credits.
4. Check that none of the variables below is set. This prints names only, and must print nothing:

   ```sh
   env | cut -d= -f1 | grep -E '^(CODEX_API_KEY|CODEX_ACCESS_TOKEN|OPENAI_)'
   ```

5. Check that `AGENTS.md` and `AGENTS.override.md` in your Codex folder (`~/.codex`) are missing or empty. Codex adds them to every request.
6. Choose a time when no five-hour period runs: the last reset has passed, and neither ChatGPT nor Codex was used since. Close both.
7. Open MilkMySub, check Codex, and note the time, both percentages and both resets, or that one is missing. A five-hour reset in the future means that a period may be running, so stop.

## Send once

In a macOS or Linux terminal, in a new empty folder. These are the options the app uses, and a test compares them.

```sh
cd "$(mktemp -d)"
echo "Reply with OK." | codex \
  exec --ephemeral --ignore-user-config --ignore-rules --strict-config \
  --skip-git-repo-check --sandbox=read-only --json --color=never --web-search=disabled \
  --no-subagents --no-read-memories '--config=approval_policy="never"' \
  --config=project_doc_max_bytes=0 --config=skills.include_instructions=false \
  --config=skills.bundled.enabled=false --config=analytics.enabled=false \
  --disable=hooks --disable=plugins --disable=remote_plugin --disable=apps \
  --disable=shell_tool --disable=unified_exec --disable=shell_snapshot \
  --disable=multi_agent --disable=goals --disable=image_generation \
  --disable=view_image --disable=browser_use --disable=browser_use_external \
  --disable=browser_use_full_cdp_access --disable=computer_use \
  --disable=in_app_browser --disable=tool_suggest \
  --disable=skill_mcp_dependency_install --disable=code_mode_host \
  --disable=sleep_tool --disable=workspace_dependencies --disable=auth_elicitation \
  --disable=daemon_auto_start --disable=daemon_updates \
  --disable=external_agent_memory_import --disable=statsig_gates -
```

Stop it with Ctrl+C after two minutes. **Whatever happens, don't run it again.** A failure or a stop doesn't show that nothing was sent.

## After

1. Success is a line with `turn.completed` and exit code 0 (`echo $?`).
2. Check Codex in MilkMySub again, right away and after five minutes. A **reported reset** about five hours after the request confirms the start. Without one it is not confirmed, whatever the CLI said. Don't send again to find out.
3. In Settings > Usage, check that no credits were used.
4. Turn automatic reload back on if you want it.

## What to record

Only the CLI version, the OS, the exit code, which event types and fields were present, whether a reset appeared and after how long. No output, account data, percentages or message text: this repository is public. Put the answer beside X1 in [codex.md](codex.md#gaps).
