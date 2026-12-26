// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import payloads from "../fixtures/opencode-account-v1.json";
import { OpenCode } from "./OpenCode";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

afterEach(() => {
  cleanup();
  vi.mocked(invoke).mockReset();
});

const unproven = [/Go subscriptionNot reported.*can list Go without a subscription/, /Go limitsNot available/,
  /Use balance.*doesn’t report/, /Automatic starts stay off/, /Go page in the OpenCode console/];

it.each([
  ["signed_out", [/1\.19\.6 is installed/, /No provider is saved.*opencode auth login/, /environment variables/], [/Set up/, /Go/]],
  ["third_party", [/1\.19\.6 is installed/, /Set upAnthropic/, /Go isn’t set up here/], [/Go subscription/, /Codex/]],
  ["open_ai", [/Set upOpenAI/, /same allowance as Codex/, /Go isn’t set up here/], [/Go subscription/]],
  ["zen", [/Set upOpenCode Zen/, /Go isn’t set up here/], [/Go subscription/]],
  ["go", [/Set upOpenCode Go, OpenCode Zen/, ...unproven], [/isn’t set up/, /Codex/]],
  ["go_and_open_ai", [/Set upOpenCode Go, OpenAI/, ...unproven, /same allowance as Codex/], []],
  ["untested", [/9\.9\.9.*Not tested with this version/, /Set upOpenCode Go/], []],
  ["unreadable", [/can’t read.*opencode auth list/], [/is installed/]],
  ["missing", [/wasn’t found. Install it/], []],
] as const)("shows %s", async (name, present, absent) => {
  vi.mocked(invoke).mockResolvedValue(payloads[name]);
  const user = userEvent.setup();
  render(<OpenCode />);
  expect(invoke).not.toHaveBeenCalled();
  await user.tab();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Check OpenCode" }));
  await user.keyboard("{Enter}");
  expect(invoke).toHaveBeenCalledExactlyOnceWith("open_code_account");
  const status = screen.getByRole("status");
  await vi.waitFor(() => expect(status.textContent).not.toMatch(/Checking/));
  for (const part of present) expect(status.textContent).toMatch(part);
  for (const part of absent) expect(status.textContent).not.toMatch(part);
  // No usage is invented, and nothing offers to start a period or takes a key.
  expect(status.textContent).not.toMatch(/%/);
  expect(screen.getAllByRole("button")).toHaveLength(1);
  expect(screen.queryByRole("textbox")).toBeNull();
});
